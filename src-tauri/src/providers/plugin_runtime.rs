use crate::cancellation::CancellationFlag;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, Mac};
use rand::RngCore;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::{
    CaughtError, Context, Ctx, Error as JsError, Exception, Function, Module, Object, Promise,
    Runtime, TypedArray,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tokio_util::io::ReaderStream;
use url::Url;

use super::browser_session_capture::validate_capture_for_runtime;
use super::credential_store::CredentialKey;
use super::plugin::PluginRuntimeSpec;
use super::plugin_secrets;
use super::sdk_runtime::{
    HostRuntimeRecorder, SdkHostBindings, AI_SDK_BOOTSTRAP, AI_SDK_CAPABILITIES_BUNDLE,
    AI_SDK_LLM_BUNDLE, AI_SDK_LLM_MODULES_BUNDLE, QUICKJS_RUNTIME_BOOTSTRAP,
};
use super::shared_http::SharedHttpClient;
use super::ProviderProfile;

mod sdk_upload;
mod control;
use control::Deadline;
use sdk_upload::{MediaInput, UploadState};

pub const DEFAULT_INVOKE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_STACK_BYTES: usize = 1024 * 1024;
/// 析构时留给插件收尾脚本的预算。独立于业务超时：运行时正是因为取消或超时才被销毁的。
const PLUGIN_DISPOSE_BUDGET: Duration = Duration::from_secs(3);
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
const MAX_STREAM_CHUNK_BYTES: usize = 64 * 1024;
const MAX_LEGACY_MEDIA_READ_BYTES: u64 = 10 * 1024 * 1024;
const MAX_MEDIA_CHUNK_BYTES: usize = 64 * 1024;
const MAX_WS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_WS_BINARY_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_WS_FRAME_BYTES: usize = 1024 * 1024;
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_EVENTS: usize = 1024;

/// 把事件压进「没有消费者」的回退队列：满了丢最旧的，绝不因此让请求失败。
fn push_bounded_event(events: &mut Vec<Value>, event: Value) {
    if events.len() >= MAX_EVENTS {
        let overflow = events.len() - MAX_EVENTS + 1;
        events.drain(..overflow);
    }
    events.push(event);
}
const MAX_CREDENTIAL_READ_WAIT: Duration = Duration::from_secs(10);
const CREDENTIAL_WORKER_COUNT: usize = 4;
// QuickJS 自身最多使用 1 MiB；网络/TLS 已投递到异步运行时后，剩余空间只承载
// 解释器、序列化和窄宿主桥。该边界只属于 JS 运行时线程，不再放大全局 tokio 栈。
const JS_WORKER_STACK_BYTES: usize = 4 * 1024 * 1024;
static JS_WORKER_SEQUENCE: AtomicU64 = AtomicU64::new(1);

pub(crate) fn spawn_js_worker<T, F>(
    role: &str,
    task: F,
) -> Result<tokio::sync::oneshot::Receiver<T>, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let sequence = JS_WORKER_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let role = role
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' {
                character
            } else {
                '-'
            }
        })
        .take(32)
        .collect::<String>();
    let name = format!("sayit-js-{role}-{sequence}");
    let thread_name = name.clone();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name(name)
        .stack_size(JS_WORKER_STACK_BYTES)
        .spawn(move || {
            crate::stack_diagnostics::prepare_current_thread();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
            crate::stack_diagnostics::forget_current_thread();
            match result {
                Ok(result) => {
                    let _ = sender.send(result);
                }
                Err(payload) => std::panic::resume_unwind(payload),
            }
        })
        .map_err(|error| format!("启动 JavaScript 运行时线程失败：{error}"))?;
    crate::application::diagnostics::event(
        "debug",
        "javascriptRuntime.threadStarted",
        json!({"threadName":thread_name,"stackBytes":JS_WORKER_STACK_BYTES}),
    );
    Ok(receiver)
}

/// 开发追踪只记协议和主机：路径和查询串里可能有密钥。
fn trace_origin(payload: &Value) -> Option<String> {
    let url = url::Url::parse(payload.get("url")?.as_str()?).ok()?;
    Some(url.origin().ascii_serialization())
}

/// 仅允许解析到公网 IP 的 DNS 解析器：在 TCP 建连前直接拦截回环、私网、链路本地与 CGNAT 地址，
/// 并将已校验的 SocketAddr 交给 reqwest 建连，防止域名解析绕过 allowedHosts 与 DNS Rebinding。
struct PublicOnlyDnsResolver;

impl reqwest::dns::Resolve for PublicOnlyDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("无法解析主机：{host}"),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            if addrs
                .iter()
                .any(|addr| super::plugin::is_forbidden_public_ip_addr(addr.ip()))
            {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("禁止访问解析到回环或内网地址的主机：{host}"),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// 插件的 HTTP 请求共用连接池（走系统代理时使用）。客户端不跟随重定向：每一跳都由
/// `prepare_fetch_redirect` 按插件权限校验。
static HTTP_CLIENT: SharedHttpClient<reqwest::Client> = SharedHttpClient::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("插件 HTTP 客户端初始化失败")
});

/// 直连公网请求专用连接池：禁用代理并启用 `PublicOnlyDnsResolver`，防止 DNS 解析至内网/回环与 DNS Rebinding。
static PUBLIC_DIRECT_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(PublicOnlyDnsResolver))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("插件公网直连 HTTP 客户端初始化失败")
});

/// `localNetwork` 回环请求专用连接池：强制直连本机，不绕经系统代理。
static LOCAL_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("插件本机回环 HTTP 客户端初始化失败")
});

pub(super) fn is_local_permitted_url(spec: &PluginRuntimeSpec, url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    is_loopback_host(host) && spec.permissions.iter().any(|value| value == "localNetwork")
}

/// 宿主显式授权的同主机私有局域网自定义地址（无论 HTTP 还是 HTTPS，均直连不走系统代理）。
pub(super) fn is_lan_permitted_url(spec: &PluginRuntimeSpec, url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    spec.allow_private_lan
        && is_private_lan_ip_host(&host)
        && host_matches_allowlist(&spec.allowed_hosts, &host)
}

fn system_proxy_intercepts(url: &Url) -> bool {
    let Ok(uri) = url.as_str().parse::<http::Uri>() else {
        return false;
    };
    hyper_util::client::proxy::matcher::Matcher::from_system()
        .intercept(&uri)
        .is_some()
}

pub(super) fn plugin_http_client(spec: &PluginRuntimeSpec, url: &Url) -> (reqwest::Client, bool) {
    if is_local_permitted_url(spec, url) || is_lan_permitted_url(spec, url) {
        return (LOCAL_HTTP_CLIENT.clone(), false);
    }
    if system_proxy_intercepts(url) {
        (HTTP_CLIENT.get(), true)
    } else {
        (PUBLIC_DIRECT_HTTP_CLIENT.clone(), false)
    }
}

/// 走系统代理时的补充 SSRF 校验：若本地 DNS 能将该域名解析到回环或内网地址，立即拒绝。
pub(super) async fn reject_forbidden_proxied_dns(url: &Url) -> Result<(), String> {
    let Some(host) = url.host_str() else {
        return Err("网络地址缺少主机名".into());
    };
    if super::plugin::is_forbidden_public_host(host) {
        return Err(format!("禁止访问回环或内网主机：{host}"));
    }
    let lookup_host_str = host.trim_start_matches('[').trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(443);
    if let Ok(addrs) = tokio::net::lookup_host((lookup_host_str, port)).await {
        for addr in addrs {
            if super::plugin::is_forbidden_public_ip_addr(addr.ip()) {
                return Err(format!("禁止访问解析到回环或内网地址的主机：{host}"));
            }
        }
    }
    Ok(())
}

/// 提前和 `url` 所在的服务器建好连接放进共享连接池，之后同域名的插件请求直接复用。
/// 不做插件网络权限校验，只能传宿主自己写定的地址，不能传插件给的地址。
pub(crate) async fn prewarm_connection(url: &str) -> Result<(), String> {
    let client = match Url::parse(url) {
        Ok(parsed) if !system_proxy_intercepts(&parsed) => PUBLIC_DIRECT_HTTP_CLIENT.clone(),
        _ => HTTP_CLIENT.get(),
    };
    client
        .head(url)
        .send()
        .await
        .map(drop)
        .map_err(|error| super::shared_http::format_error_chain(&error))
}

fn wait_for_host_io<T, F>(future: F) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    crate::async_rt::spawn(async move {
        let _ = sender.send(future.await);
    });
    receiver
        .recv()
        .map_err(|_| "宿主异步 I/O 任务意外退出".to_string())?
}

struct CredentialReadRequest {
    credentials: super::credential_store::CredentialStoreHandle,
    key: CredentialKey,
    response: tokio::sync::oneshot::Sender<Result<Option<String>, String>>,
}

static CREDENTIAL_READ_WORKERS: LazyLock<std::sync::mpsc::SyncSender<CredentialReadRequest>> =
    LazyLock::new(|| {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<CredentialReadRequest>(16);
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..CREDENTIAL_WORKER_COUNT {
            let receiver = receiver.clone();
            std::thread::Builder::new()
                .name(format!("sayit-credential-read-{index}"))
                .spawn(move || loop {
                    let request = receiver
                        .lock()
                        .ok()
                        .and_then(|receiver| receiver.recv().ok());
                    let Some(request) = request else {
                        break;
                    };
                    let result = request.credentials.get(&request.key);
                    let _ = request.response.send(result);
                })
                .expect("credential read worker must start");
        }
        sender
    });

struct RuntimeOwner {
    cancelled: Weak<CancellationFlag>,
    wake: Weak<tokio::sync::Notify>,
}
type RuntimeOwnerMap = HashMap<String, HashMap<String, RuntimeOwner>>;
static PLUGIN_RUNTIME_OWNERS: LazyLock<(Mutex<RuntimeOwnerMap>, Condvar)> =
    LazyLock::new(|| (Mutex::new(HashMap::new()), Condvar::new()));

struct RuntimeOwnerRegistration {
    namespace: String,
    id: String,
}

impl RuntimeOwnerRegistration {
    fn register(
        namespace: String,
        cancelled: &Arc<CancellationFlag>,
        wake: &Arc<tokio::sync::Notify>,
    ) -> Result<Self, String> {
        let id = uuid::Uuid::new_v4().to_string();
        PLUGIN_RUNTIME_OWNERS
            .0
            .lock()
            .map_err(|_| "插件运行时所有权锁定失败".to_string())?
            .entry(namespace.clone())
            .or_default()
            .insert(
                id.clone(),
                RuntimeOwner {
                    cancelled: Arc::downgrade(cancelled),
                    wake: Arc::downgrade(wake),
                },
            );
        Ok(Self { namespace, id })
    }
}

impl Drop for RuntimeOwnerRegistration {
    fn drop(&mut self) {
        if let Ok(mut owners) = PLUGIN_RUNTIME_OWNERS.0.lock() {
            if let Some(namespace) = owners.get_mut(&self.namespace) {
                namespace.remove(&self.id);
                if namespace.is_empty() {
                    owners.remove(&self.namespace);
                }
            }
            PLUGIN_RUNTIME_OWNERS.1.notify_all();
        }
    }
}

/// 卸载/停用前按 source namespace 取消所有在途 QuickJS，并等待 Drop 完成 SDK
/// unregisterSource、会话 close 与宿主网络资源回收。
pub fn drain_plugin_namespace(namespace: &str, timeout: Duration) -> Result<usize, String> {
    let deadline = Instant::now() + timeout;
    let mut owners = PLUGIN_RUNTIME_OWNERS
        .0
        .lock()
        .map_err(|_| "插件运行时所有权锁定失败".to_string())?;
    let mut cancelled_count = 0;
    loop {
        let active = owners
            .get_mut(namespace)
            .map(|entries| {
                entries.retain(|_, value| {
                    let Some(cancelled) = value.cancelled.upgrade() else {
                        return false;
                    };
                    if !cancelled.swap(true, Ordering::Relaxed) {
                        cancelled_count += 1;
                    }
                    if let Some(wake) = value.wake.upgrade() {
                        wake.notify_one();
                    }
                    true
                });
                entries.len()
            })
            .unwrap_or_default();
        if active == 0 {
            owners.remove(namespace);
            return Ok(cancelled_count);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(format!(
                "插件 {namespace} 仍有 {active} 个运行时未释放，已取消卸载"
            ));
        }
        let (next, _) = PLUGIN_RUNTIME_OWNERS
            .1
            .wait_timeout(owners, deadline.saturating_duration_since(now))
            .map_err(|_| "等待插件运行时释放失败".to_string())?;
        owners = next;
    }
}

#[derive(Clone)]
struct SafeResolver;

struct SafeLoader {
    root: PathBuf,
}

impl Resolver for SafeResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        if !name.starts_with("./") && !name.starts_with("../") {
            return Err(JsError::new_resolving_message(
                base,
                name,
                "只允许插件目录内的相对导入",
            ));
        }
        let base_dir = Path::new(base).parent().unwrap_or_else(|| Path::new(""));
        let mut normalized = PathBuf::new();
        for component in base_dir.join(name).components() {
            match component {
                Component::Normal(value) => normalized.push(value),
                Component::CurDir => {}
                Component::ParentDir => {
                    if !normalized.pop() {
                        return Err(JsError::new_resolving_message(
                            base,
                            name,
                            "相对导入不能跳出插件目录",
                        ));
                    }
                }
                _ => {
                    return Err(JsError::new_resolving_message(
                        base,
                        name,
                        "模块路径必须是相对路径",
                    ))
                }
            }
        }
        if normalized.extension().is_none() {
            normalized.set_extension("js");
        }
        Ok(normalized.to_string_lossy().replace('\\', "/"))
    }
}

impl Loader for SafeLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, rquickjs::module::Declared>> {
        let relative = Path::new(name);
        if relative.is_absolute()
            || relative.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(JsError::new_loading_message(name, "非法模块路径"));
        }
        let path = self.root.join(relative);
        let canonical_root = self
            .root
            .canonicalize()
            .map_err(|error| JsError::new_loading_message(name, error.to_string()))?;
        let canonical_path = path
            .canonicalize()
            .map_err(|error| JsError::new_loading_message(name, error.to_string()))?;
        if !canonical_path.starts_with(canonical_root)
            || !matches!(
                canonical_path.extension().and_then(|value| value.to_str()),
                Some("js" | "mjs")
            )
        {
            return Err(JsError::new_loading_message(
                name,
                "模块必须是插件目录内的 JavaScript 文件",
            ));
        }
        let source = std::fs::read(&canonical_path)
            .map_err(|error| JsError::new_loading_message(name, error.to_string()))?;
        Module::declare(ctx.clone(), name, source)
    }
}

enum WsCommand {
    Send(Message),
    Close { code: Option<u16>, reason: String },
}

struct HttpStreamState {
    response: reqwest::Response,
    pending: VecDeque<u8>,
    total_bytes: usize,
    trace: Option<HttpStreamTrace>,
}

/// 开发追踪：响应头到达只说明服务端开始回了，整次请求要记到响应体读完或流被关闭。
struct HttpStreamTrace {
    started: std::time::Instant,
    headers_ms: u64,
    origin: Option<String>,
}

impl HttpStreamTrace {
    fn finish(self) {
        crate::application::dev_trace::mark(
            crate::application::dev_trace::HTTP_RESPONSE,
            json!({
                "ms":self.started.elapsed().as_millis() as u64,
                "headersMs":self.headers_ms,
                "origin":self.origin,
            }),
        );
    }
}

#[derive(Clone)]
struct HostEventSender {
    sender: std::sync::mpsc::SyncSender<Value>,
    wake: Arc<tokio::sync::Notify>,
}
impl HostEventSender {
    fn send(&self, event: Value) -> Result<(), std::sync::mpsc::TrySendError<Value>> {
        self.sender.try_send(event)?;
        // 先入队再通知；Notify 保留一个许可，覆盖检查队列与进入等待之间的到达。
        self.wake.notify_one();
        Ok(())
    }
}

const MAX_STORAGE_BYTES: usize = 1024 * 1024;
const MAX_ACTIVE_TIMERS: usize = 128;
const MAX_ACTIVE_HTTP_STREAMS: usize = 16;
const MAX_ACTIVE_WS_CONNECTIONS: usize = 8;
const MAX_ACTIVE_SPANS: usize = 128;
const MAX_WS_SEND_QUEUE: usize = 256;
const MAX_HOST_EVENT_QUEUE: usize = 4096;
const RESERVED_LOCAL_PORTS: &[u16] = &[5155, 5156];

struct HostState {
    spec: PluginRuntimeSpec,
    bailian_workspace: Option<String>,
    inputs: HashMap<String, PathBuf>,
    events: Arc<Mutex<Vec<Value>>>,
    ws_connections: HashMap<String, mpsc::Sender<WsCommand>>,
    http_streams: HashMap<String, HttpStreamState>,
    timers: HashMap<String, Arc<AtomicBool>>,
    ws_events_tx: HostEventSender,
    ws_events_rx: std::sync::mpsc::Receiver<Value>,
    cancelled: Arc<CancellationFlag>,
    event_tx: Option<mpsc::Sender<Value>>,
    deadline: Arc<Deadline>,
    sdk: Option<SdkHostBindings>,
    spans: HashMap<String, Instant>,
    pending_request_bodies: HashMap<String, Vec<u8>>,
    uploads: HashMap<String, UploadState>,
    media_inputs: HashMap<String, MediaInput>,
}

fn sdk_encode_utf8<'js>(ctx: Ctx<'js>, text: String) -> Result<TypedArray<'js, u8>, JsError> {
    if text.len() > MAX_REQUEST_BODY_BYTES {
        return Err(JsError::new_from_js_message(
            "string", "Uint8Array", "UTF-8 编码超过 16 MiB 限制",
        ));
    }
    TypedArray::new(ctx, text.into_bytes())
}

fn sdk_media_chunk_reader<'js>(
    host: Arc<Mutex<HostState>>,
) -> impl Fn(Ctx<'js>, String) -> Result<TypedArray<'js, u8>, JsError> {
    move |ctx, payload| {
        let parsed = serde_json::from_str(&payload).unwrap_or(Value::Null);
        let bytes = host
            .lock()
            .map_err(|_| "宿主状态锁定失败".to_string())
            .and_then(|mut state| state.media_read_chunk(parsed))
            .map_err(|message| Exception::throw_message(&ctx, &message))?;
        TypedArray::new(ctx, bytes)
    }
}

fn sanitize_bailian_workspace(profile: &ProviderProfile) -> Option<String> {
    if profile.id != super::BAILIAN_PROVIDER_ID {
        return None;
    }
    let raw = profile
        .config
        .get("workspaceId")
        .and_then(Value::as_str)?
        .trim();
    if raw.is_empty() || raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    Some(raw.to_owned())
}

fn is_aliyuncs_host(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        let lower = host.to_ascii_lowercase();
        lower == "aliyuncs.com" || lower.ends_with(".aliyuncs.com")
    })
}

fn should_inject_bailian_workspace(
    headers: &serde_json::Map<String, Value>,
    url: &Url,
    workspace: Option<&str>,
) -> Option<String> {
    let ws = workspace?;
    if !is_aliyuncs_host(url) {
        return None;
    }
    if headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case("x-dashscope-workspace"))
    {
        return None;
    }
    Some(ws.to_owned())
}

impl HostState {
    fn new(
        spec: PluginRuntimeSpec,
        bailian_workspace: Option<String>,
        inputs: HashMap<String, PathBuf>,
        events: Arc<Mutex<Vec<Value>>>,
        cancelled: Arc<CancellationFlag>,
        event_tx: Option<mpsc::Sender<Value>>,
        deadline: Arc<Deadline>,
        sdk: Option<SdkHostBindings>,
        host_wake: Arc<tokio::sync::Notify>,
    ) -> Self {
        let (ws_events_tx, ws_events_rx) = std::sync::mpsc::sync_channel(MAX_HOST_EVENT_QUEUE);
        Self {
            spec,
            bailian_workspace,
            inputs,
            events,
            ws_connections: HashMap::new(),
            http_streams: HashMap::new(),
            timers: HashMap::new(),
            ws_events_tx: HostEventSender {
                sender: ws_events_tx,
                wake: host_wake,
            },
            ws_events_rx,
            cancelled,
            event_tx,
            deadline,
            sdk,
            spans: HashMap::new(),
            pending_request_bodies: HashMap::new(),
            uploads: HashMap::new(),
            media_inputs: HashMap::new(),
        }
    }

    fn store_request_body(&mut self, bytes: &[u8]) -> Result<String, String> {
        if bytes.len() > MAX_REQUEST_BODY_BYTES {
            return Err("HTTP 请求体超过 16 MiB 限制".into());
        }
        // JS 调用会紧接着同步消费此句柄；只保留最新一份，避免恶意或异常脚本囤积宿主内存。
        self.pending_request_bodies.clear();
        let id = uuid::Uuid::new_v4().to_string();
        self.pending_request_bodies
            .insert(id.clone(), bytes.to_vec());
        Ok(id)
    }

    fn call(&mut self, operation: &str, payload: Value) -> Result<Value, String> {
        match operation {
            "base64.encode" => {
                let bytes = payload_bytes(&payload)?;
                Ok(json!(
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                ))
            }
            "base64.decode" => {
                let value = payload
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or("缺少 value")?;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(value)
                    .map_err(|error| format!("Base64 解码失败：{error}"))?;
                Ok(json!(bytes))
            }
            "text.decodeUtf8" => String::from_utf8(payload_bytes(&payload)?)
                .map(Value::String)
                .map_err(|_| "UTF-8 解码失败".into()),
            "crypto.randomBytes" => {
                let size = payload
                    .get("size")
                    .and_then(Value::as_u64)
                    .unwrap_or(16)
                    .min(4096) as usize;
                let mut bytes = vec![0_u8; size];
                rand::rng().fill_bytes(&mut bytes);
                Ok(json!(bytes))
            }
            "crypto.sha256" => Ok(json!(hex_lower(&Sha256::digest(payload_bytes(&payload)?)))),
            "crypto.hmacSha256" => {
                let key = value_bytes(payload.get("key").ok_or("缺少 key")?)?;
                let data = value_bytes(payload.get("data").ok_or("缺少 data")?)?;
                let mut hmac =
                    Hmac::<Sha256>::new_from_slice(&key).map_err(|error| error.to_string())?;
                hmac.update(&data);
                Ok(json!(hex_lower(&hmac.finalize().into_bytes())))
            }
            "time.now" => Ok(json!(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis())),
            "time.sleep" => {
                let millis = payload
                    .get("millis")
                    .and_then(Value::as_u64)
                    .unwrap_or_default()
                    .min(30_000);
                if millis == 0 {
                    return Ok(Value::Null);
                }
                let cancelled = self.cancelled.clone();
                let deadline = self.deadline.clone();
                wait_for_host_io(async move {
                    tokio::select! {
                        biased;
                        _ = wait_for_stop(cancelled.clone(), deadline) => {
                            Err(if cancelled.load(Ordering::Relaxed) { "插件操作已取消" } else { "插件操作超时" }.into())
                        },
                        _ = tokio::time::sleep(Duration::from_millis(millis)) => Ok(Value::Null),
                    }
                })
            }
            "storage.get" => {
                let key = storage_key(&payload)?;
                Ok(self.load_storage()?.remove(&key).unwrap_or(Value::Null))
            }
            "storage.set" => {
                let key = storage_key(&payload)?;
                let mut storage = self.load_storage()?;
                storage.insert(key, payload.get("value").cloned().unwrap_or(Value::Null));
                self.save_storage(&storage)?;
                Ok(Value::Null)
            }
            "storage.delete" => {
                let key = storage_key(&payload)?;
                let mut storage = self.load_storage()?;
                storage.remove(&key);
                self.save_storage(&storage)?;
                Ok(Value::Null)
            }
            "resource.readBytes" => Ok(json!(self.read_resource(&payload)?)),
            "resource.readText" => String::from_utf8(self.read_resource(&payload)?)
                .map(Value::String)
                .map_err(|_| "插件资源不是 UTF-8 文本".into()),
            "cancel.isCancelled" => Ok(json!(self.cancelled.load(Ordering::Relaxed))),
            "http.request" => self.http_request(payload),
            "http.stream.open" => self.http_stream_open(payload),
            "http.stream.read" => self.http_stream_read(payload),
            "http.stream.close" => self.http_stream_close(payload),
            "http.upload.open" => self.upload_open(payload),
            "http.upload.write" => self.upload_write(payload),
            "http.upload.finish" => self.upload_finish(payload),
            "http.upload.close" => self.upload_close(payload),
            "http.file.open" => self.upload_file(payload),
            "websocket.open" => self.websocket_open(payload),
            "websocket.send" => self.websocket_send(payload),
            "websocket.close" => self.websocket_close(payload),
            "media.read" => self.media_read(payload),
            "media.describe" => self.media_describe(payload),
            "media.releaseAll" => {
                self.media_inputs.clear();
                Ok(Value::Null)
            }
            "credential.get" => self.credential_get(payload),
            "plugin.credential.get" => self.plugin_credential_get(payload),
            "runtime.log" => self.runtime_log(payload),
            "runtime.trace.start" => self.runtime_trace_start(payload),
            "runtime.trace.end" => self.runtime_trace_end(payload),
            "timer.open" => self.timer_open(payload),
            "timer.close" => self.timer_close(payload),
            "emit" => {
                // host.emit 是单向通知，不能反过来把发出它的那次请求弄失败。
                //
                // 有接收端时，队列满意味着消费端跟不上、关闭意味着调用方已经不听了，
                // 两种都不是插件的错。没有接收端时回退队列在生产路径上根本没有读取方
                // （`take_events` 只有测试在用），以前它只增不减，累计满 MAX_EVENTS 之后每次
                // emit 都返回 Err：任何用 host.emit 的插件最终都会随机「插件执行失败」。
                let event = payload.get("event").cloned().unwrap_or(payload);
                if let Some(tx) = &self.event_tx {
                    if let Err(error) = tx.try_send(event) {
                        crate::dlog!(
                            "[plugin {}] 事件未送达：{error}",
                            self.spec.plugin_id
                        );
                    }
                    return Ok(Value::Null);
                }
                let mut events = self.events.lock().map_err(|_| "插件事件队列锁定失败")?;
                push_bounded_event(&mut events, event);
                Ok(Value::Null)
            }
            "log" => {
                let level = payload
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("info");
                let message = payload
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let line = format!(
                    "[plugin {}][{}] {}",
                    self.spec.plugin_id,
                    level,
                    redact(message)
                );
                crate::dlog!("{line}");
                Ok(Value::Null)
            }
            _ => Err(format!("未知宿主 API：{operation}")),
        }
    }

    fn close_active_resources(&mut self) {
        for (_, tx) in self.ws_connections.drain() {
            let _ = tx.try_send(WsCommand::Close {
                code: None,
                reason: String::new(),
            });
        }
        self.http_streams.clear();
        self.uploads.clear();
        self.media_inputs.clear();
        for (_, stopped) in self.timers.drain() {
            stopped.store(true, Ordering::Relaxed);
        }
        self.spans.clear();
        self.pending_request_bodies.clear();
    }

    fn take_host_events(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        while events.len() < MAX_EVENTS {
            match self.ws_events_rx.try_recv() {
                Ok(event) => {
                    if event.get("type").and_then(Value::as_str) == Some("websocketClose") {
                        if let Some(id) = event.get("connectionId").and_then(Value::as_str) {
                            self.ws_connections.remove(id);
                        }
                    }
                    if event.get("type").and_then(Value::as_str) == Some("timerFired") {
                        if let Some(id) = event.get("timerId").and_then(Value::as_str) {
                            self.timers.remove(id);
                        }
                    }
                    events.push(event);
                }
                Err(_) => break,
            }
        }
        // 每轮最多分发 MAX_EVENTS；剩余事件不能因合并通知而滞留。
        if events.len() == MAX_EVENTS {
            self.ws_events_tx.wake.notify_one();
        }
        events
    }

    fn load_storage(&self) -> Result<serde_json::Map<String, Value>, String> {
        if self.spec.data_dir.as_os_str().is_empty() {
            return Ok(serde_json::Map::new());
        }
        let path = self.spec.data_dir.join("storage.json");
        if !path.exists() {
            return Ok(serde_json::Map::new());
        }
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        serde_json::from_slice(&bytes).map_err(|error| format!("插件存储损坏：{error}"))
    }

    fn read_resource(&self, payload: &Value) -> Result<Vec<u8>, String> {
        let relative = payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or("资源读取缺少 path")?;
        let path = Path::new(relative);
        if path.is_absolute()
            || path.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err("资源路径必须位于插件目录内".into());
        }
        let root = self
            .spec
            .root
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let resource = self
            .spec
            .root
            .join(path)
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !resource.starts_with(root) || !resource.is_file() {
            return Err("插件资源不存在或越界".into());
        }
        let metadata = resource.metadata().map_err(|error| error.to_string())?;
        if metadata.len() > 1024 * 1024 {
            return Err("单个插件资源不能超过 1 MiB".into());
        }
        std::fs::read(resource).map_err(|error| error.to_string())
    }

    fn save_storage(&self, value: &serde_json::Map<String, Value>) -> Result<(), String> {
        if self.spec.data_dir.as_os_str().is_empty() {
            return Err("当前运行时未分配存储目录".into());
        }
        let encoded = serde_json::to_vec(value).map_err(|error| error.to_string())?;
        if encoded.len() > MAX_STORAGE_BYTES {
            return Err("插件本地存储超过 1 MiB 限制".into());
        }
        std::fs::create_dir_all(&self.spec.data_dir).map_err(|error| error.to_string())?;
        let target = self.spec.data_dir.join("storage.json");
        let temporary = storage_temp_path(&self.spec.data_dir);
        if let Err(error) = std::fs::write(&temporary, encoded) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        if let Err(error) = std::fs::rename(&temporary, target) {
            let _ = std::fs::remove_file(&temporary);
            return Err(error.to_string());
        }
        Ok(())
    }

    fn http_request(&mut self, payload: Value) -> Result<Value, String> {
        let (started, origin) = (std::time::Instant::now(), trace_origin(&payload));
        let response = self.open_http_response(payload)?;
        let cancelled = self.cancelled.clone();
        let deadline = self.deadline.clone();
        let result = wait_for_host_io(async move {
            let status = response.status().as_u16();
            let response_headers = response_headers(&response);
            let mut stream = response.bytes_stream();
            let mut bytes = Vec::new();
            loop {
                let chunk = tokio::select! {
                    chunk = stream.next() => chunk.transpose().map_err(|error| super::shared_http::format_error_chain(&error))?,
                    _ = wait_for_stop(cancelled.clone(), deadline.clone()) => {
                        return Err(stop_reason(&cancelled, &deadline));
                    }
                };
                let Some(chunk) = chunk else { break };
                if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                    return Err("HTTP 响应超过 16 MiB 限制".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(json!({
                "status": status,
                "headers": response_headers,
                "bodyText": String::from_utf8_lossy(&bytes),
                "bodyBase64": base64::engine::general_purpose::STANDARD.encode(&bytes),
            }))
        });
        crate::application::dev_trace::mark(
            crate::application::dev_trace::HTTP_RESPONSE,
            json!({"ms":started.elapsed().as_millis() as u64,"origin":origin}),
        );
        result
    }

    fn http_stream_open(&mut self, payload: Value) -> Result<Value, String> {
        if self.http_streams.len() >= MAX_ACTIVE_HTTP_STREAMS {
            return Err("插件同时打开的 HTTP 流超过上限".into());
        }
        let (started, origin) = (std::time::Instant::now(), trace_origin(&payload));
        let response = self.open_http_response(payload)?;
        let headers_ms = started.elapsed().as_millis() as u64;
        let result = self.register_http_response(response);
        if let Some(state) = result["streamId"]
            .as_str()
            .and_then(|stream_id| self.http_streams.get_mut(stream_id))
        {
            state.trace = Some(HttpStreamTrace {
                started,
                headers_ms,
                origin,
            });
        }
        Ok(result)
    }

    fn register_http_response(&mut self, response: reqwest::Response) -> Value {
        let stream_id = uuid::Uuid::new_v4().to_string();
        let result = json!({
            "streamId": stream_id,
            "status": response.status().as_u16(),
            "headers": response_headers(&response),
            "url": response.url().as_str(),
        });
        self.http_streams.insert(
            stream_id,
            HttpStreamState {
                response,
                pending: VecDeque::new(),
                total_bytes: 0,
                trace: None,
            },
        );
        result
    }

    fn http_stream_read(&mut self, payload: Value) -> Result<Value, String> {
        let stream_id = payload
            .get("streamId")
            .and_then(Value::as_str)
            .ok_or("流式读取缺少 streamId")?;
        let mut state = self
            .http_streams
            .remove(stream_id)
            .ok_or("HTTP 流不存在或已关闭")?;
        if state.pending.is_empty() {
            let cancelled = self.cancelled.clone();
            let deadline = self.deadline.clone();
            let (next_state, chunk) = wait_for_host_io(async move {
                tokio::select! {
                    chunk = state.response.chunk() => {
                        let chunk = chunk.map_err(|error| super::shared_http::format_error_chain(&error))?;
                        Ok((state, chunk))
                    },
                    _ = wait_for_stop(cancelled.clone(), deadline.clone()) => {
                        Err(stop_reason(&cancelled, &deadline))
                    }
                }
            })?;
            state = next_state;
            let Some(chunk) = chunk else {
                if let Some(trace) = state.trace.take() {
                    trace.finish();
                }
                return Ok(json!({"done": true}));
            };
            state.total_bytes = state.total_bytes.saturating_add(chunk.len());
            if state.total_bytes > MAX_STREAM_BYTES {
                return Err("HTTP 流超过 64 MiB 限制".into());
            }
            state.pending.extend(chunk);
        }
        let count = state.pending.len().min(MAX_STREAM_CHUNK_BYTES);
        let bytes: Vec<u8> = state.pending.drain(..count).collect();
        self.http_streams.insert(stream_id.to_string(), state);
        Ok(json!({"done": false, "bytes": bytes}))
    }

    fn http_stream_close(&mut self, payload: Value) -> Result<Value, String> {
        let stream_id = payload
            .get("streamId")
            .and_then(Value::as_str)
            .ok_or("关闭流缺少 streamId")?;
        let closed = self.http_streams.remove(stream_id);
        if let Some(trace) = closed.and_then(|mut state| state.trace.take()) {
            trace.finish();
        }
        Ok(Value::Null)
    }

    fn open_http_response(&mut self, payload: Value) -> Result<reqwest::Response, String> {
        require_network_permission(&self.spec)?;
        let mut method = payload
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_uppercase()
            .parse::<reqwest::Method>()
            .map_err(|_| "非法 HTTP 方法")?;
        let mut url = parse_allowed_url(
            &self.spec,
            payload
                .get("url")
                .and_then(Value::as_str)
                .ok_or("HTTP 请求缺少 url")?,
            &["https"],
        )?;
        let mut headers = payload
            .get("headers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut body = request_body(&payload, &self.inputs, &mut self.pending_request_bodies)?;
        let spec = self.spec.clone();
        let bailian_workspace = self.bailian_workspace.clone();
        let cancelled = self.cancelled.clone();
        let deadline = self.deadline.clone();
        wait_for_host_io(async move {
            for _ in 0..=5 {
                let (client, proxied) = plugin_http_client(&spec, &url);
                if proxied {
                    reject_forbidden_proxied_dns(&url).await?;
                }
                let mut request = client.request(method.clone(), url.clone());
                for (name, value) in &headers {
                    if let Some(value) = value.as_str() {
                        request = request.header(name, value);
                    }
                }
                if let Some(ws) =
                    should_inject_bailian_workspace(&headers, &url, bailian_workspace.as_deref())
                {
                    request = request.header("X-DashScope-WorkSpace", ws);
                }
                match &body {
                    Some(RequestBody::Bytes(body)) => request = request.body(body.clone()),
                    Some(RequestBody::Input(path)) => {
                        let file = tokio::fs::File::open(path)
                            .await
                            .map_err(|error| error.to_string())?;
                        request = request.body(reqwest::Body::wrap_stream(ReaderStream::new(file)));
                    }
                    None => {}
                }
                let response = tokio::select! {
                    response = request.send() => response.map_err(|error| super::shared_http::format_error_chain(&error))?,
                    _ = wait_for_stop(cancelled.clone(), deadline.clone()) => {
                        return Err(stop_reason(&cancelled, &deadline));
                    },
                };
                if let Some(next) = prepare_fetch_redirect(
                    &spec,
                    response.status(),
                    &url,
                    response.headers().get(reqwest::header::LOCATION),
                    &mut method,
                    &mut headers,
                    &mut body,
                )? {
                    url = next;
                    continue;
                }
                return Ok(response);
            }
            Err("HTTP 重定向次数过多".into())
        })
    }

    fn media_read(&self, payload: Value) -> Result<Value, String> {
        let (path, size, mime_type, filename) =
            self.media_description(&payload, MAX_LEGACY_MEDIA_READ_BYTES)?;
        let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
        debug_assert_eq!(bytes.len() as u64, size);
        Ok(json!({"bytes": bytes, "mimeType": mime_type, "filename": filename}))
    }

    fn media_describe(&mut self, payload: Value) -> Result<Value, String> {
        if self.sdk.is_none() {
            return Err("当前运行上下文未注入 SDK 媒体作用域".into());
        }
        let reference = payload.get("ref").and_then(Value::as_str)
            .ok_or("媒体读取缺少 ref")?;
        let input = self.sdk_media_input(reference)?;
        input.describe()
    }

    fn media_read_chunk(&mut self, payload: Value) -> Result<Vec<u8>, String> {
        if self.sdk.is_none() {
            return Err("当前运行上下文未注入 SDK 媒体作用域".into());
        }
        let offset = payload
            .get("offset")
            .and_then(Value::as_u64)
            .ok_or("媒体分块读取缺少 offset")?;
        let requested = payload
            .get("length")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or("媒体分块读取缺少 length")?;
        if requested == 0 || requested > MAX_MEDIA_CHUNK_BYTES {
            return Err("媒体分块大小必须在 1 到 64 KiB 之间".into());
        }
        let reference = payload.get("ref").and_then(Value::as_str)
            .ok_or("媒体读取缺少 ref")?;
        self.sdk_media_input(reference)?.read_chunk(offset, requested)
    }

    fn media_description(
        &self,
        payload: &Value,
        max_bytes: u64,
    ) -> Result<(&Path, u64, String, String), String> {
        let reference = payload
            .get("ref")
            .and_then(Value::as_str)
            .ok_or("媒体读取缺少 ref")?;
        let path = self.inputs.get(reference).ok_or("无效或过期的媒体句柄")?;
        let metadata = path.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() > max_bytes {
            return Err(format!(
                "媒体句柄不是普通文件或超过 {} MiB",
                max_bytes / (1024 * 1024)
            ));
        }
        let filename = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("media")
            .to_string();
        Ok((
            path,
            metadata.len(),
            media_mime_type(path).to_string(),
            filename,
        ))
    }

    fn credential_get(&self, payload: Value) -> Result<Value, String> {
        let sdk = self
            .sdk
            .as_ref()
            .ok_or("当前运行上下文未注入 SDK 凭据作用域")?;
        let scope = payload
            .get("scope")
            .and_then(Value::as_str)
            .ok_or("凭据读取缺少 scope")?;
        let provider_id = payload
            .get("providerId")
            .and_then(Value::as_str)
            .ok_or("凭据读取缺少 providerId")?;
        if !sdk.permits_credential(scope, provider_id) {
            return Err("SDK 运行上下文无权读取该供应商凭据".into());
        }
        let value = self.read_credential(&sdk.credentials, &sdk.credential_key)?;
        Ok(json!({"value": value}))
    }

    fn plugin_credential_get(&self, payload: Value) -> Result<Value, String> {
        let field = payload
            .get("field")
            .and_then(Value::as_str)
            .ok_or("插件凭据读取缺少 field")?;
        if !self.spec.secret_fields.iter().any(|value| value == field) {
            return Err(format!("插件未声明 secret 配置字段：{field}"));
        }
        let credentials = self
            .spec
            .credentials
            .as_ref()
            .ok_or("插件运行时未绑定 CredentialStore")?;
        let key = if let Some(shared_provider_id) = self.spec.credential_provider_id.as_deref() {
            if !self.spec.official_signed {
                return Err("非官方签名插件禁止复用内置供应商凭据".into());
            }
            CredentialKey::provider(shared_provider_id, field)?
        } else {
            CredentialKey::plugin(&self.spec.plugin_id, &self.sdk_provider_id(), field)?
        };
        Ok(self
            .read_credential(credentials, &key)?
            .map(Value::String)
            .unwrap_or(Value::Null))
    }

    fn read_credential(
        &self,
        credentials: &super::credential_store::CredentialStoreHandle,
        key: &CredentialKey,
    ) -> Result<Option<String>, String> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err("SDK_RUNTIME_CANCELLED".into());
        }
        let operation_deadline = self
            .deadline
            .get()
            .map_err(|_| "SDK 凭据读取截止时间锁定失败")?;
        let credential_deadline = operation_deadline.min(Instant::now() + MAX_CREDENTIAL_READ_WAIT);
        if Instant::now() >= credential_deadline {
            return Err("SDK_RUNTIME_TIMEOUT：本地加密凭据读取未在宿主截止时间内完成".into());
        }
        let (response, result) = tokio::sync::oneshot::channel();
        CREDENTIAL_READ_WORKERS
            .try_send(CredentialReadRequest {
                credentials: credentials.clone(),
                key: key.clone(),
                response,
            })
            .map_err(|_| "本地加密凭据读取队列繁忙，请稍后重试".to_string())?;
        let cancelled = self.cancelled.clone();
        wait_for_host_io(async move {
            tokio::select! {
                biased;
                _ = cancelled.cancelled() => Err("SDK_RUNTIME_CANCELLED".into()),
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(credential_deadline)) => Err("SDK_RUNTIME_TIMEOUT：本地加密凭据读取未在宿主截止时间内完成".into()),
                result = result => result.map_err(|_| "本地加密凭据读取工作线程意外退出".to_string())?,
            }
        })
    }

    fn sdk_provider_id(&self) -> String {
        self.sdk
            .as_ref()
            .map(|binding| binding.provider_id.clone())
            .unwrap_or_default()
    }

    fn runtime_log(&self, payload: Value) -> Result<Value, String> {
        let sdk = self
            .sdk
            .as_ref()
            .ok_or("当前运行上下文未注入 SDK 日志作用域")?;
        let context = payload.get("context").cloned().unwrap_or(Value::Null);
        sdk.recorder.record(json!({
            "type": "log",
            "ownerId": sdk.owner_id,
            "requestId": sdk.request_id,
            "providerId": sdk.provider_id,
            "level": safe_log_level(payload.get("level").and_then(Value::as_str)),
            "message": sanitize_runtime_message(payload.get("message")),
            "metadata": sanitize_runtime_metadata(&context),
        }));
        Ok(Value::Null)
    }

    fn runtime_trace_start(&mut self, payload: Value) -> Result<Value, String> {
        if self.spans.len() >= MAX_ACTIVE_SPANS {
            return Err("插件活跃追踪 span 超过上限".into());
        }
        let sdk = self
            .sdk
            .as_ref()
            .ok_or("当前运行上下文未注入 SDK 追踪作用域")?;
        let span_id = uuid::Uuid::new_v4().to_string();
        self.spans.insert(span_id.clone(), Instant::now());
        sdk.recorder.record(json!({
            "type": "trace.start",
            "spanId": span_id,
            "ownerId": sdk.owner_id,
            "requestId": sdk.request_id,
            "providerId": sdk.provider_id,
            "name": safe_identifier(payload.get("name").and_then(Value::as_str)),
            "metadata": sanitize_runtime_metadata(payload.get("attributes").unwrap_or(&Value::Null)),
        }));
        Ok(json!({"spanId": span_id}))
    }

    fn runtime_trace_end(&mut self, payload: Value) -> Result<Value, String> {
        let sdk = self
            .sdk
            .as_ref()
            .ok_or("当前运行上下文未注入 SDK 追踪作用域")?;
        let span_id = payload
            .get("spanId")
            .and_then(Value::as_str)
            .ok_or("结束追踪缺少 spanId")?;
        let started = self
            .spans
            .remove(span_id)
            .ok_or("追踪 span 不存在或已结束")?;
        sdk.recorder.record(json!({
            "type": "trace.end",
            "spanId": span_id,
            "ownerId": sdk.owner_id,
            "requestId": sdk.request_id,
            "providerId": sdk.provider_id,
            "durationMs": started.elapsed().as_millis(),
            "failed": !payload.get("error").unwrap_or(&Value::Null).is_null(),
        }));
        Ok(Value::Null)
    }

    fn timer_open(&mut self, payload: Value) -> Result<Value, String> {
        self.timers.retain(|_, stopped| !stopped.load(Ordering::Relaxed));
        if self.timers.len() >= MAX_ACTIVE_TIMERS {
            return Err("插件活跃定时器超过上限".into());
        }
        let millis = payload
            .get("millis")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or_default()
            .min(30.0 * 60.0 * 1000.0) as u64;
        let timer_id = uuid::Uuid::new_v4().to_string();
        let stopped = Arc::new(AtomicBool::new(false));
        let task_stopped = stopped.clone();
        let event_id = timer_id.clone();
        let events = self.ws_events_tx.clone();
        crate::async_rt::spawn(async move {
            tokio::time::sleep(Duration::from_millis(millis)).await;
            if !task_stopped.swap(true, Ordering::AcqRel) {
                let _ = events.send(json!({"type":"timerFired","timerId":event_id}));
            }
        });
        self.timers.insert(timer_id.clone(), stopped);
        Ok(json!({"timerId":timer_id}))
    }

    fn timer_close(&mut self, payload: Value) -> Result<Value, String> {
        let timer_id = payload
            .get("timerId")
            .and_then(Value::as_str)
            .ok_or("关闭定时器缺少 timerId")?;
        if let Some(stopped) = self.timers.remove(timer_id) {
            stopped.store(true, Ordering::Relaxed);
        }
        Ok(Value::Null)
    }

    fn websocket_open(&mut self, payload: Value) -> Result<Value, String> {
        require_network_permission(&self.spec)?;
        self.ws_connections.retain(|_, tx| !tx.is_closed());
        if self.ws_connections.len() >= MAX_ACTIVE_WS_CONNECTIONS {
            return Err("插件同时打开的 WebSocket 连接超过上限".into());
        }
        let url = parse_allowed_url(
            &self.spec,
            payload
                .get("url")
                .and_then(Value::as_str)
                .ok_or("WebSocket 缺少 url")?,
            &["wss"],
        )?;
        let mut headers = payload
            .get("headers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if let Some(ws) = should_inject_bailian_workspace(
            &headers,
            &url,
            self.bailian_workspace.as_deref(),
        ) {
            headers.insert("X-DashScope-WorkSpace".into(), Value::String(ws));
        }
        let protocols = match payload.get("protocols") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(value)) => vec![value.clone()],
            Some(Value::Array(values)) => values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .filter(|value| !value.is_empty())
                        .map(ToString::to_string)
                        .ok_or_else(|| "WebSocket protocols 必须是非空字符串".to_string())
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err("WebSocket protocols 必须是字符串或字符串数组".into()),
        };
        let local_permitted = is_local_permitted_url(&self.spec, &url);
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, mut rx) = mpsc::channel(MAX_WS_SEND_QUEUE);
        let events = self.ws_events_tx.clone();
        let event_id = id.clone();
        let cancelled = self.cancelled.clone();
        let deadline = self.deadline.clone();
        crate::async_rt::spawn(async move {
            let ws_config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
                .max_frame_size(Some(MAX_WS_FRAME_BYTES));
            let connection = (|| {
                let mut request = url
                    .as_str()
                    .into_client_request()
                    .map_err(|error| error.to_string())?;
                for (name, value) in headers {
                    let Some(value) = value.as_str() else {
                        continue;
                    };
                    let name = name
                        .parse::<tokio_tungstenite::tungstenite::http::HeaderName>()
                        .map_err(|error| error.to_string())?;
                    let value = value
                        .parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()
                        .map_err(|error| error.to_string())?;
                    request.headers_mut().insert(name, value);
                }
                if !protocols.is_empty() {
                    let value = protocols
                        .join(", ")
                        .parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()
                        .map_err(|error| format!("非法 WebSocket subprotocol：{error}"))?;
                    request.headers_mut().insert(
                        tokio_tungstenite::tungstenite::http::header::SEC_WEBSOCKET_PROTOCOL,
                        value,
                    );
                }
                Ok::<_, String>(request)
            })();
            let connect_ws = async move {
                let request = connection?;
                if local_permitted {
                    tokio_tungstenite::connect_async_with_config(request, Some(ws_config), false)
                        .await
                        .map_err(|error| error.to_string())
                } else {
                    let host = url.host_str().ok_or("WebSocket 地址缺少主机名")?;
                    let lookup_host_str = host.trim_start_matches('[').trim_end_matches(']');
                    let port = url.port_or_known_default().unwrap_or(443);
                    let addrs: Vec<std::net::SocketAddr> =
                        tokio::net::lookup_host((lookup_host_str, port))
                            .await
                            .map_err(|error| format!("解析 WebSocket 主机失败：{error}"))?
                            .collect();
                    if addrs.is_empty() {
                        return Err(format!("无法解析 WebSocket 主机：{host}"));
                    }
                    if addrs
                        .iter()
                        .any(|addr| super::plugin::is_forbidden_public_ip_addr(addr.ip()))
                    {
                        return Err(format!("禁止插件连接解析到回环或内网地址的 WebSocket 主机：{host}"));
                    }
                    let mut tcp_stream = None;
                    let mut last_error = None;
                    for addr in addrs {
                        match tokio::net::TcpStream::connect(addr).await {
                            Ok(stream) => {
                                tcp_stream = Some(stream);
                                break;
                            }
                            Err(err) => last_error = Some(err),
                        }
                    }
                    let tcp_stream = tcp_stream.ok_or_else(|| {
                        format!(
                            "连接 WebSocket 主机失败：{}",
                            last_error
                                .map(|e| e.to_string())
                                .unwrap_or_else(|| "无可用地址".into())
                        )
                    })?;
                    tokio_tungstenite::client_async_tls_with_config(
                        request,
                        tcp_stream,
                        Some(ws_config),
                        None,
                    )
                    .await
                    .map_err(|error| error.to_string())
                }
            };
            match tokio::select! {
                result = tokio::time::timeout(WS_CONNECT_TIMEOUT, connect_ws) => {
                    match result {
                        Ok(inner) => inner,
                        Err(_) => Err("WebSocket 连接握手超时".into()),
                    }
                }
                _ = wait_for_stop(cancelled.clone(), deadline.clone()) => Err(stop_reason(&cancelled, &deadline)),
            } {
                Ok((stream, _)) => {
                    let (mut writer, mut reader) = stream.split();
                    let _ =
                        events.send(json!({"type":"websocketOpen","connectionId":event_id}));
                    loop {
                        tokio::select! {
                            command = rx.recv() => match command {
                                Some(WsCommand::Send(message)) => { if writer.send(message).await.is_err() { break; } }
                                Some(WsCommand::Close { code, reason }) => {
                                    let frame = code.map(|code| tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                        code: code.into(),
                                        reason: reason.into(),
                                    });
                                    let _ = writer.send(Message::Close(frame)).await;
                                    break;
                                }
                                None => { let _ = writer.close().await; break; }
                            },
                            incoming = reader.next() => match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    let _ = events.send(json!({"type":"websocketMessage","connectionId":event_id,"text":text.as_str()}));
                                }
                                Some(Ok(Message::Binary(bytes))) => {
                                    if bytes.len() > MAX_WS_BINARY_MESSAGE_BYTES {
                                        let _ = events.send(json!({"type":"websocketError","connectionId":event_id,"message":"WebSocket 二进制消息超过大小上限"}));
                                        break;
                                    }
                                    let _ = events.send(json!({"type":"websocketMessage","connectionId":event_id,"bytes":bytes.to_vec()}));
                                }
                                Some(Ok(Message::Close(_))) | None => break,
                                Some(Ok(_)) => {}
                                Some(Err(error)) => { let _ = events.send(json!({"type":"websocketError","connectionId":event_id,"message":error.to_string()})); break; }
                            },
                            _ = wait_for_stop(cancelled.clone(), deadline.clone()) => break,
                        }
                    }
                }
                Err(error) => {
                    let _ = events.send(json!({"type":"websocketError","connectionId":event_id,"message":error}));
                }
            }
            let _ = events.send(json!({"type":"websocketClose","connectionId":event_id}));
        });
        self.ws_connections.insert(id.clone(), tx);
        Ok(json!({"connectionId": id}))
    }

    fn websocket_send(&self, payload: Value) -> Result<Value, String> {
        let id = payload
            .get("connectionId")
            .and_then(Value::as_str)
            .ok_or("缺少 connectionId")?;
        let tx = self.ws_connections.get(id).ok_or("WebSocket 连接不存在")?;
        let message = if let Some(text) = payload.get("text").and_then(Value::as_str) {
            if text.len() > MAX_WS_MESSAGE_BYTES {
                return Err("WebSocket 文本消息超过大小上限".into());
            }
            Message::Text(text.to_string().into())
        } else {
            let bytes = value_bytes(payload.get("bytes").ok_or("缺少 text 或 bytes")?)?;
            if bytes.len() > MAX_WS_BINARY_MESSAGE_BYTES {
                return Err("WebSocket 二进制消息超过大小上限".into());
            }
            Message::Binary(bytes.into())
        };
        tx.try_send(WsCommand::Send(message))
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => "WebSocket 发送队列已满",
                mpsc::error::TrySendError::Closed(_) => "WebSocket 已关闭",
            })?;
        Ok(Value::Null)
    }

    fn websocket_close(&mut self, payload: Value) -> Result<Value, String> {
        let id = payload
            .get("connectionId")
            .and_then(Value::as_str)
            .ok_or("缺少 connectionId")?;
        if let Some(tx) = self.ws_connections.remove(id) {
            let code = payload
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|value| u16::try_from(value).ok());
            let reason = payload
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(123)
                .collect();
            let _ = tx.try_send(WsCommand::Close { code, reason });
        }
        Ok(Value::Null)
    }
}

impl Drop for HostState {
    fn drop(&mut self) {
        self.close_active_resources();
    }
}

pub struct JsProviderRuntime {
    _runtime: Runtime,
    context: Context,
    host: Arc<Mutex<HostState>>,
    host_wake: Arc<tokio::sync::Notify>,
    events: Arc<Mutex<Vec<Value>>>,
    deadline: Arc<Deadline>,
    cancelled: Arc<CancellationFlag>,
    /// 正在执行析构收尾脚本。置位期间中断处理器忽略 `cancelled`，只认新的 deadline。
    disposing: Arc<AtomicBool>,
    _owner: RuntimeOwnerRegistration,
}

struct PluginRuntimeRecorder;

impl HostRuntimeRecorder for PluginRuntimeRecorder {
    fn record(&self, _event: Value) {}
}

fn plugin_sdk_bindings(
    spec: &PluginRuntimeSpec,
    profile: &ProviderProfile,
    request_id: &str,
) -> Result<SdkHostBindings, String> {
    let field = spec
        .secret_fields
        .first()
        .map(String::as_str)
        .unwrap_or("apiKey");
    Ok(SdkHostBindings {
        owner_id: spec.source_namespace.clone(),
        provider_id: profile.id.clone(),
        request_id: request_id.to_string(),
        credential_scopes: spec
            .capabilities
            .iter()
            .map(|capability| capability.kind.clone())
            .collect(),
        credential_key: if let Some(shared_provider_id) = spec.credential_provider_id.as_deref() {
            if !spec.official_signed {
                return Err("非官方签名插件禁止复用内置供应商凭据".into());
            }
            CredentialKey::provider(shared_provider_id, field)?
        } else {
            CredentialKey::plugin(&spec.plugin_id, &profile.id, field)?
        },
        credentials: spec.credentials.clone().unwrap_or_default(),
        recorder: Arc::new(PluginRuntimeRecorder),
    })
}

pub fn create_plugin_capability_runtime(
    spec: PluginRuntimeSpec,
    profile: &ProviderProfile,
    request_id: &str,
    timeout: Duration,
    cancelled: Arc<CancellationFlag>,
    inputs: HashMap<String, PathBuf>,
) -> Result<JsProviderRuntime, String> {
    let sdk = plugin_sdk_bindings(&spec, profile, request_id)?;
    JsProviderRuntime::create_with_sdk_bindings(spec, profile, timeout, cancelled, inputs, sdk)
}

pub fn create_plugin_llm_runtime(
    spec: PluginRuntimeSpec,
    profile: &ProviderProfile,
    request_id: &str,
    timeout: Duration,
    cancelled: Arc<CancellationFlag>,
    event_tx: Option<mpsc::Sender<Value>>,
) -> Result<JsProviderRuntime, String> {
    let sdk = plugin_sdk_bindings(&spec, profile, request_id)?;
    JsProviderRuntime::create_with_sdk_bindings_and_event_sender(
        spec,
        profile,
        timeout,
        cancelled,
        HashMap::new(),
        event_tx,
        sdk,
    )
}

impl JsProviderRuntime {
    pub fn create(
        spec: PluginRuntimeSpec,
        profile: &ProviderProfile,
        timeout: Duration,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
    ) -> Result<Self, String> {
        Self::create_with_event_sender_and_sdk(
            spec, profile, timeout, cancelled, inputs, None, None,
        )
    }

    fn create_with_event_sender(
        spec: PluginRuntimeSpec,
        profile: &ProviderProfile,
        timeout: Duration,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        event_tx: Option<mpsc::Sender<Value>>,
    ) -> Result<Self, String> {
        Self::create_with_event_sender_and_sdk(
            spec, profile, timeout, cancelled, inputs, event_tx, None,
        )
    }

    // 9.13 安装真实 SDK bundle 后由统一 SdkRuntimeHost 调用；9.12b 先锁定宿主注入边界。
    #[allow(dead_code)]
    pub fn create_with_sdk_bindings(
        spec: PluginRuntimeSpec,
        profile: &ProviderProfile,
        timeout: Duration,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        sdk: SdkHostBindings,
    ) -> Result<Self, String> {
        Self::create_with_event_sender_and_sdk(
            spec,
            profile,
            timeout,
            cancelled,
            inputs,
            None,
            Some(sdk),
        )
    }

    pub(crate) fn create_with_sdk_bindings_and_event_sender(
        spec: PluginRuntimeSpec,
        profile: &ProviderProfile,
        timeout: Duration,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        event_tx: Option<mpsc::Sender<Value>>,
        sdk: SdkHostBindings,
    ) -> Result<Self, String> {
        Self::create_with_event_sender_and_sdk(
            spec,
            profile,
            timeout,
            cancelled,
            inputs,
            event_tx,
            Some(sdk),
        )
    }

    fn create_with_event_sender_and_sdk(
        spec: PluginRuntimeSpec,
        profile: &ProviderProfile,
        timeout: Duration,
        cancelled: Arc<CancellationFlag>,
        inputs: HashMap<String, PathBuf>,
        event_tx: Option<mpsc::Sender<Value>>,
        sdk: Option<SdkHostBindings>,
    ) -> Result<Self, String> {
        if spec.trust == "signed-untrusted" {
            return Err(format!(
                "插件 {} 的签名密钥尚未受信任，请从「模型 › 插件」重新安装并确认发布者",
                spec.plugin_id
            ));
        }
        if !spec.data_dir.as_os_str().is_empty() {
            std::fs::create_dir_all(&spec.data_dir).map_err(|error| error.to_string())?;
        }
        let runtime = Runtime::new().map_err(js_error)?;
        runtime.set_memory_limit(MAX_MEMORY_BYTES);
        runtime.set_max_stack_size(MAX_STACK_BYTES);
        runtime.set_loader(
            SafeResolver,
            SafeLoader {
                root: spec.root.clone(),
            },
        );
        let deadline = Arc::new(Deadline::new(Instant::now() + timeout));
        let disposing = Arc::new(AtomicBool::new(false));
        let interrupt_deadline = deadline.clone();
        let interrupt_cancelled = cancelled.clone();
        let interrupt_disposing = disposing.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            // 析构收尾期间忽略 `cancelled`：运行时正是因为取消或超时才被销毁的，
            // 继续沿用那两个条件会让插件的 dispose 在第一条语句就被打断，
            // 收尾代码（关连接、退登录、落盘）永远跑不到。收尾另有自己的 deadline。
            let cancelled_now = interrupt_cancelled.load(Ordering::Relaxed)
                && !interrupt_disposing.load(Ordering::Relaxed);
            cancelled_now || interrupt_deadline.expired()
        })));
        let context = Context::full(&runtime).map_err(js_error)?;
        let events = Arc::new(Mutex::new(Vec::new()));
        let load_ai_sdk = sdk.is_some();
        let host_wake = Arc::new(tokio::sync::Notify::new());
        let host = Arc::new(Mutex::new(HostState::new(
            spec.clone(),
            sanitize_bailian_workspace(profile),
            inputs,
            events.clone(),
            cancelled.clone(),
            event_tx,
            deadline.clone(),
            sdk,
            host_wake.clone(),
        )));
        // 只有声明浏览器登录的插件才能接收会话。无界面 SDK 进程仅绑定单次请求凭据。
        let session = if spec.browser_session.is_some() {
            plugin_secrets::load_session(&spec)?
        } else {
            Value::Null
        };
        if let Err(reason) = validate_capture_for_runtime(
            spec.browser_session.as_ref(),
            &session,
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_millis() as u64)
                .unwrap_or_default(),
        ) {
            return Err(format!(
                "浏览器临时会话凭据已失效：{reason}。请打开登录窗口并重新同步会话"
            ));
        }
        // 所有权必须在**跑任何插件代码之前**登记。
        //
        // 原来它在模块求值 + capability 注册 + `__sayitInitialize` 全跑完之后才注册，
        // 于是 `drain_plugin_namespace` 完全看不到「正在初始化」的运行时：既不置
        // cancelled 也不等待就返回 0，卸载流程随后直接 `remove_dir_all` 删掉插件目录。
        // 逃逸出来的 QuickJS 运行时会继续用已被删除的凭据跑云端识别，直到自己的
        // deadline（最长 10 分钟）。提前登记还有一个好处：初始化期间也能被取消——
        // 中断处理器与 promise 泵都会检查同一个 `cancelled`。
        let owner = RuntimeOwnerRegistration::register(
            spec.source_namespace.clone(),
            &cancelled,
            &host_wake,
        )?;
        context.with(|ctx| -> Result<(), String> {
            let host_call_state = host.clone();
            let host_call = Function::new(
                ctx.clone(),
                move |operation: String, payload: String| -> String {
                    let parsed = serde_json::from_str(&payload).unwrap_or(Value::Null);
                    let result = host_call_state
                        .lock()
                        .map_err(|_| "宿主状态锁定失败".to_string())
                        .and_then(|mut state| state.call(&operation, parsed));
                    serde_json::to_string(&match result {
                        Ok(value) => json!({"ok":true,"value":value}),
                        Err(message) => json!({"ok":false,"error":message}),
                    })
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"宿主返回序列化失败"}"#.into())
                },
            )
            .map_err(js_error)?;
            ctx.globals()
                .set("__sayitHostCall", host_call)
                .map_err(js_error)?;
            ctx.globals()
                .set("__sayitHostEncodeUtf8", Function::new(ctx.clone(), sdk_encode_utf8).map_err(js_error)?)
                .map_err(js_error)?;
            let request_body_state = host.clone();
            let store_request_body = Function::new(
                ctx.clone(),
                move |bytes: TypedArray<u8>| -> Result<String, JsError> {
                    let bytes = bytes.as_bytes().ok_or_else(|| {
                        JsError::new_from_js_message(
                            "Uint8Array",
                            "request body",
                            "请求体缓冲区已失效",
                        )
                    })?;
                    request_body_state
                        .lock()
                        .map_err(|_| {
                            JsError::new_from_js_message(
                                "HostState",
                                "request body",
                                "宿主状态锁定失败",
                            )
                        })?
                        .store_request_body(bytes)
                        .map_err(|message| {
                            JsError::new_from_js_message("Uint8Array", "request body", message)
                        })
                },
            )
            .map_err(js_error)?;
            ctx.globals()
                .set("__sayitHostStoreRequestBody", store_request_body)
                .map_err(js_error)?;
            // 媒体分块直接以 Uint8Array 返回：经 JSON 数字数组中转时每字节都要建值、序列化再解析，
            // 10 MiB 整文件读取在调试构建里要数秒，足以耗尽插件调用的截止时间。
            let read_media_chunk = Function::new(ctx.clone(), sdk_media_chunk_reader(host.clone()))
                .map_err(js_error)?;
            ctx.globals()
                .set("__sayitHostReadMediaChunk", read_media_chunk)
                .map_err(js_error)?;
            eval_cached_script(
                &ctx,
                &BC_QUICKJS_RUNTIME_BOOTSTRAP,
                "quickjs-runtime-bootstrap.js",
                QUICKJS_RUNTIME_BOOTSTRAP,
            )?;
            if load_ai_sdk {
                eval_cached_script(
                    &ctx,
                    &BC_AI_SDK_CAPABILITIES_BUNDLE,
                    "ai-sdk-capabilities.js",
                    AI_SDK_CAPABILITIES_BUNDLE,
                )?;
                eval_cached_script(
                    &ctx,
                    &BC_AI_SDK_LLM_BUNDLE,
                    "ai-sdk-llm.js",
                    AI_SDK_LLM_BUNDLE,
                )?;
                eval_cached_script(
                    &ctx,
                    &BC_AI_SDK_LLM_MODULES_BUNDLE,
                    "ai-sdk-llm-modules.js",
                    AI_SDK_LLM_MODULES_BUNDLE,
                )?;
                eval_cached_script(
                    &ctx,
                    &BC_AI_SDK_BOOTSTRAP,
                    "ai-sdk-bootstrap.js",
                    AI_SDK_BOOTSTRAP,
                )?;
            }
            eval_cached_script(&ctx, &BC_HOST_BOOTSTRAP, "host-bootstrap.js", HOST_BOOTSTRAP)?;
            let (entry_name, source) = if spec.trust == "builtin"
                && spec.entrypoint
                    == Path::new(super::sdk_runtime::online::BUILTIN_ENTRYPOINT)
            {
                (
                    "connector/index.js".to_string(),
                    super::sdk_runtime::online::BUILTIN_SOURCE
                        .as_bytes()
                        .to_vec(),
                )
            } else {
                let source = std::fs::read(&spec.entrypoint).map_err(|error| error.to_string())?;
                let entry_name = spec
                    .entrypoint
                    .strip_prefix(&spec.root)
                    .map_err(|_| "插件入口不在插件目录内")?
                    .to_string_lossy()
                    .replace('\\', "/");
                (entry_name, source)
            };
            let module = Module::declare(ctx.clone(), entry_name, source).map_err(js_error)?;
            let (module, promise) = module.eval().map_err(js_error)?;
            // top-level await 同样可能等在 setTimeout / 长连接上，必须走会投递宿主事件的泵。
            // 此刻 __sayitProvider 尚未创建，所以不回调插件的 onHostEvent。
            pump_promise::<()>(&ctx, promise, &host, &cancelled, &deadline, false)?;
            let factory: Function = module
                .get("default")
                .map_err(|_| "插件入口必须默认导出 createProvider(host) 函数".to_string())?;
            let host_object: Object = ctx.globals().get("__sayitHost").map_err(js_error)?;
            let provider: Object = factory.call((host_object,)).map_err(js_error)?;
            ctx.globals()
                .set("__sayitProvider", provider)
                .map_err(js_error)?;
            let sdk_capabilities: Vec<_> = spec
                .capabilities
                .iter()
                .filter(|cap| cap.kind != super::plugin_capability::SPEECH_TRANSLATION_KIND)
                .collect();
            if !sdk_capabilities.is_empty() {
                if !load_ai_sdk {
                    return Err("Plugin API v5 capability 必须通过 SDK RuntimeContext 加载".into());
                }
                let register: Function = ctx
                    .globals()
                    .get("__sayitRegisterPluginCapabilities")
                    .map_err(js_error)?;
                register
                    .call::<_, ()>((
                        spec.source_namespace.as_str(),
                        serde_json::to_string(&sdk_capabilities)
                            .map_err(|error| error.to_string())?,
                    ))
                    .map_err(|error| js_error_with_context(&ctx, error))?;
            }
            let init: Function = ctx.globals().get("__sayitInitialize").map_err(js_error)?;
            let request = json!({
                "providerId": profile.id,
                "config": crate::providers::sanitized_config(profile),
                "session": session,
                "permissions": spec.permissions,
            });
            let promise: Promise = init
                .call((serde_json::to_string(&request).map_err(|error| error.to_string())?,))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            pump_promise::<String>(&ctx, promise, &host, &cancelled, &deadline, true)?;
            Ok(())
        })?;
        Ok(Self {
            _runtime: runtime,
            context,
            host,
            host_wake,
            events,
            deadline,
            cancelled,
            disposing,
            _owner: owner,
        })
    }

    pub fn call(&self, method: &str, payload: &Value, timeout: Duration) -> Result<Value, String> {
        self.deadline.set(Instant::now() + timeout)?;
        if self.cancelled.load(Ordering::Relaxed) {
            return Err("插件操作已取消".into());
        }
        let result = self.context.with(|ctx| {
            let call: Function = ctx.globals().get("__sayitInvoke").map_err(js_error)?;
            let promise: Promise = call
                .call((
                    method,
                    serde_json::to_string(payload).map_err(|error| error.to_string())?,
                ))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            let result = self.finish_promise_with_host_events(&ctx, promise)?;
            serde_json::from_str(&result)
                .map_err(|error| format!("插件返回值不是合法 JSON：{error}"))
        });
        if result.is_err() {
            if let Ok(mut host) = self.host.lock() {
                host.close_active_resources();
            }
        }
        result
    }

    pub fn execute_capability(
        &self,
        module_id: &str,
        payload: &Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.deadline.set(Instant::now() + timeout)?;
        let result = self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginCapabilityExecute")
                .map_err(js_error)?;
            let promise: Promise = call
                .call((
                    module_id,
                    serde_json::to_string(payload).map_err(|error| error.to_string())?,
                    request_id,
                    timeout.as_millis().min(u64::MAX as u128) as u64,
                ))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            let result = self.finish_promise_with_host_events(&ctx, promise)?;
            serde_json::from_str(&result)
                .map_err(|error| format!("插件 capability 返回值不是合法 JSON：{error}"))
        });
        if result.is_err() {
            if let Ok(mut host) = self.host.lock() {
                host.close_active_resources();
            }
        }
        result
    }

    pub fn execute_llm(
        &self,
        module_id: &str,
        payload: &Value,
        request_id: &str,
        streaming: bool,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.deadline.set(Instant::now() + timeout)?;
        let result = self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginLlmExecute")
                .map_err(js_error)?;
            let promise: Promise = call
                .call((
                    module_id,
                    serde_json::to_string(payload).map_err(|error| error.to_string())?,
                    request_id,
                    streaming,
                    timeout.as_millis().min(u64::MAX as u128) as u64,
                ))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            let result = self.finish_promise_with_host_events(&ctx, promise)?;
            serde_json::from_str(&result)
                .map_err(|error| format!("插件 LLM 返回值不是合法 JSON：{error}"))
        });
        if result.is_err() {
            if let Ok(mut host) = self.host.lock() {
                host.close_active_resources();
            }
        }
        result
    }

    pub fn discover_llm(
        &self,
        module_id: &str,
        request_id: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.deadline.set(Instant::now() + timeout)?;
        self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginLlmDiscover")
                .map_err(js_error)?;
            let promise: Promise = call
                .call((
                    module_id,
                    request_id,
                    timeout.as_millis().min(u64::MAX as u128) as u64,
                ))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            let result = self.finish_promise_with_host_events(&ctx, promise)?;
            serde_json::from_str(&result)
                .map_err(|error| format!("插件 LLM 模型发现返回值不是合法 JSON：{error}"))
        })
    }

    #[allow(dead_code)]
    pub fn cancel_llm(&self, request_id: &str) -> Result<(), String> {
        self.context.with(|ctx| {
            let cancel: Function = ctx
                .globals()
                .get("__sayitPluginLlmCancel")
                .map_err(js_error)?;
            cancel
                .call::<_, ()>((request_id,))
                .map_err(|error| js_error_with_context(&ctx, error))
        })
    }

    pub fn open_capability_session(
        &self,
        module_id: &str,
        payload: &Value,
        request_id: &str,
        timeout: Duration,
    ) -> Result<(), String> {
        self.deadline.set(Instant::now() + timeout)?;
        self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginCapabilityOpen")
                .map_err(js_error)?;
            let promise: Promise = call
                .call((
                    module_id,
                    serde_json::to_string(payload).map_err(|error| error.to_string())?,
                    request_id,
                    timeout.as_millis().min(u64::MAX as u128) as u64,
                ))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            self.finish_promise_with_host_events(&ctx, promise)?;
            Ok(())
        })
    }

    pub fn send_capability_audio(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.deadline.set(Instant::now() + Duration::from_secs(5))?;
        self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginCapabilitySendAudio")
                .map_err(js_error)?;
            let audio = TypedArray::<u8>::new(ctx.clone(), bytes).map_err(js_error)?;
            let promise: Promise = call
                .call((audio,))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            self.finish_promise_with_host_events(&ctx, promise)?;
            Ok(())
        })
    }

    pub fn finish_capability_session(&self, timeout: Duration) -> Result<Value, String> {
        self.deadline.set(Instant::now() + timeout)?;
        self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginCapabilityFinish")
                .map_err(js_error)?;
            let promise: Promise = call
                .call(())
                .map_err(|error| js_error_with_context(&ctx, error))?;
            let result = self.finish_promise_with_host_events(&ctx, promise)?;
            serde_json::from_str(&result)
                .map_err(|error| format!("插件 capability 收尾结果不是合法 JSON：{error}"))
        })
    }

    pub fn close_capability_session(&self) -> Result<(), String> {
        self.context.with(|ctx| {
            let call: Function = ctx
                .globals()
                .get("__sayitPluginCapabilityClose")
                .map_err(js_error)?;
            let promise: Promise = call
                .call(())
                .map_err(|error| js_error_with_context(&ctx, error))?;
            self.finish_promise_with_host_events(&ctx, promise)?;
            Ok(())
        })
    }

    pub fn call_audio(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.deadline.set(Instant::now() + Duration::from_secs(5))?;
        let result = self.context.with(|ctx| {
            let call: Function = ctx.globals().get("__sayitAudio").map_err(js_error)?;
            let audio = TypedArray::<u8>::new(ctx.clone(), bytes).map_err(js_error)?;
            let promise: Promise = call
                .call((audio,))
                .map_err(|error| js_error_with_context(&ctx, error))?;
            self.finish_promise_with_host_events(&ctx, promise)?;
            Ok(())
        });
        if result.is_err() {
            if let Ok(mut host) = self.host.lock() {
                host.close_active_resources();
            }
        }
        result
    }

    fn finish_promise_with_host_events<'js>(
        &self,
        ctx: &Ctx<'js>,
        promise: Promise<'js>,
    ) -> Result<String, String> {
        pump_promise(
            ctx,
            promise,
            &self.host,
            &self.cancelled,
            &self.deadline,
            true,
        )
    }

    pub(crate) fn host_events_ready(&self) -> &tokio::sync::Notify {
        &self.host_wake
    }

    pub fn refresh_deadline(&self, timeout: Duration) -> Result<(), String> {
        self.deadline.set(Instant::now() + timeout)
    }

    pub fn dispatch_host_events(&self) -> Result<(), String> {
        let events = self
            .host
            .lock()
            .map_err(|_| "宿主状态锁定失败")?
            .take_host_events();
        for event in events {
            self.deadline.set(Instant::now() + Duration::from_secs(5))?;
            self.context
                .with(|ctx| self.dispatch_sdk_host_event(&ctx, &event))?;
            self.call("onHostEvent", &event, Duration::from_secs(5))?;
        }
        Ok(())
    }

    fn dispatch_sdk_host_event<'js>(&self, ctx: &Ctx<'js>, event: &Value) -> Result<(), String> {
        dispatch_sdk_host_event_in(ctx, event)
    }

    pub fn take_events(&self) -> Vec<Value> {
        self.events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn sdk_resource_counts(&self) -> (usize, usize, usize) {
        self.host
            .lock()
            .map(|state| {
                (
                    state.http_streams.len() + state.uploads.len(),
                    state.ws_connections.len(),
                    state.spans.len() + state.timers.len(),
                )
            })
            .unwrap_or((usize::MAX, usize::MAX, usize::MAX))
    }
}

impl Drop for JsProviderRuntime {
    fn drop(&mut self) {
        let namespace = self
            .host
            .lock()
            .ok()
            .map(|host| host.spec.source_namespace.clone())
            .unwrap_or_default();
        if !namespace.is_empty() {
            // 给收尾脚本一个干净的执行窗口：清掉取消/超时导致的中断条件，换成独立预算。
            // 否则中断处理器会在 dispose 的第一条语句就把它打断，而错误又被整个吞掉，
            // 表现为插件的连接、登录态与待落盘数据全部泄漏且毫无线索。
            self.disposing.store(true, Ordering::Relaxed);
            if let Err(error) = self.deadline.set(Instant::now() + PLUGIN_DISPOSE_BUDGET) {
                crate::development_debug_log("plugin-runtime", format_args!("dispose deadline: {error}"));
            }
            let host = self.host.clone();
            // 收尾期间用一个独立的取消位：promise 泵也检查 cancelled，沿用原来那个会让
            // 收尾在第一次轮询就返回「插件操作已取消」。中断处理器那边由 disposing 屏蔽。
            let dispose_cancelled = Arc::new(CancellationFlag::new(false));
            let deadline = self.deadline.clone();
            let outcome = self.context.with(|ctx| -> Result<(), String> {
                let dispose: Function = ctx
                    .globals()
                    .get("__sayitDisposePluginModules")
                    .map_err(js_error)?;
                let promise: Promise = dispose
                    .call((namespace,))
                    .map_err(|error| js_error_with_context(&ctx, error))?;
                // 收尾脚本同样可能 await 定时器或关闭握手，必须走会投递宿主事件的泵。
                // 此时插件对象可能已半失效，不再回调它的 onHostEvent。
                pump_promise::<String>(&ctx, promise, &host, &dispose_cancelled, &deadline, false)?;
                Ok(())
            });
            if let Err(error) = outcome {
                crate::dlog!("[plugin-runtime] 插件收尾脚本失败：{error}");
            }
        }
        if let Ok(mut host) = self.host.lock() {
            host.close_active_resources();
        }
    }
}

pub async fn execute_capability_cancellable<F>(
    spec: &PluginRuntimeSpec,
    profile: &ProviderProfile,
    module_id: &str,
    mut payload: Value,
    timeout: Duration,
    cancel: Option<Arc<CancellationFlag>>,
    mut on_event: F,
) -> Result<Value, String>
where
    F: FnMut(&Value) + Send,
{
    let spec = spec.clone();
    let profile = profile.clone();
    let module_id = module_id.to_string();
    let request_id = uuid::Uuid::new_v4().to_string();
    let cancelled = cancel.unwrap_or_else(|| Arc::new(CancellationFlag::new(false)));
    let (inputs, input_descriptor) = take_input_handle(&mut payload)?;
    if let Some(input) = input_descriptor {
        if let Some(object) = payload.as_object_mut() {
            object.insert("input".into(), input);
        }
    }
    let sdk = plugin_sdk_bindings(&spec, &profile, &request_id)?;
    let (event_tx, mut event_rx) = mpsc::channel(MAX_EVENTS);
    let cancel_on_drop = cancelled.cancel_on_drop();
    let mut task = spawn_js_worker("plugin-capability", move || {
        let runtime = JsProviderRuntime::create_with_sdk_bindings_and_event_sender(
            spec,
            &profile,
            timeout,
            cancelled,
            inputs,
            Some(event_tx),
            sdk,
        )?;
        let result = runtime.execute_capability(&module_id, &payload, &request_id, timeout)?;
        runtime.dispatch_host_events()?;
        Ok::<_, String>(result)
    })?;
    loop {
        tokio::select! {
            result = &mut task => {
                while let Ok(event) = event_rx.try_recv() {
                    on_event(&event);
                }
                cancel_on_drop.disarm();
                return result.map_err(|error| format!("插件 capability 运行线程失败：{error}"))?;
            }
            Some(event) = event_rx.recv() => on_event(&event),
        }
    }
}

pub async fn invoke<F>(
    spec: &PluginRuntimeSpec,
    profile: &ProviderProfile,
    operation: &str,
    payload: Value,
    timeout: Duration,
    on_event: F,
) -> Result<Value, String>
where
    F: FnMut(&Value) + Send,
{
    invoke_cancellable(spec, profile, operation, payload, timeout, None, on_event).await
}

pub async fn invoke_cancellable<F>(
    spec: &PluginRuntimeSpec,
    profile: &ProviderProfile,
    operation: &str,
    mut payload: Value,
    timeout: Duration,
    cancel: Option<Arc<CancellationFlag>>,
    mut on_event: F,
) -> Result<Value, String>
where
    F: FnMut(&Value) + Send,
{
    let spec = spec.clone();
    let profile = profile.clone();
    let operation = operation.to_string();
    let cancelled = cancel.unwrap_or_else(|| Arc::new(CancellationFlag::new(false)));
    let (inputs, input_descriptor) = take_input_handle(&mut payload)?;
    if let Some(input) = input_descriptor {
        if let Some(object) = payload.as_object_mut() {
            object.insert("input".into(), input);
        }
    }
    let (event_tx, mut event_rx) = mpsc::channel(MAX_EVENTS);
    let cancel_on_drop = cancelled.cancel_on_drop();
    let mut task = spawn_js_worker("plugin-invoke", move || {
        let runtime = JsProviderRuntime::create_with_event_sender(
            spec,
            &profile,
            timeout,
            cancelled,
            inputs,
            Some(event_tx),
        )?;
        let result = runtime.call(
            "invoke",
            &json!({"operation":operation,"payload":payload}),
            timeout,
        )?;
        runtime.dispatch_host_events()?;
        Ok::<_, String>(result)
    })?;
    loop {
        tokio::select! {
            result = &mut task => {
                while let Ok(event) = event_rx.try_recv() {
                    on_event(&event);
                }
                cancel_on_drop.disarm();
                return result.map_err(|error| format!("插件运行线程失败：{error}"))?;
            }
            Some(event) = event_rx.recv() => on_event(&event),
        }
    }
}

fn take_input_handle(
    payload: &mut Value,
) -> Result<(HashMap<String, PathBuf>, Option<Value>), String> {
    let Some(path) = payload
        .as_object_mut()
        .and_then(|object| object.remove("filePath"))
        .and_then(|value| value.as_str().map(ToString::to_string))
    else {
        return Ok((HashMap::new(), None));
    };
    let metadata =
        std::fs::metadata(&path).map_err(|error| format!("读取插件输入失败：{error}"))?;
    if !metadata.is_file() {
        return Err("插件输入不是普通文件".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let descriptor = json!({"id":id,"size":metadata.len(),"name":Path::new(&path).file_name().and_then(|value| value.to_str()).unwrap_or("audio")});
    Ok((HashMap::from([(id, PathBuf::from(path))]), Some(descriptor)))
}

pub(crate) use super::custom_llm::{
    is_loopback_host, is_private_lan_ip_host, validate_custom_http_endpoint,
};

fn plaintext_scheme(secure: &str) -> Option<&'static str> {
    match secure {
        "https" => Some("http"),
        "wss" => Some("ws"),
        _ => None,
    }
}

fn host_matches_allowlist(allowed_hosts: &[String], host: &str) -> bool {
    allowed_hosts.iter().any(|rule| {
        let rule = rule.to_ascii_lowercase();
        rule.strip_prefix("*.")
            .map(|suffix| host.ends_with(&format!(".{suffix}")) && host != suffix)
            .unwrap_or(host == rule)
    })
}

fn parse_allowed_url(spec: &PluginRuntimeSpec, raw: &str, schemes: &[&str]) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|error| format!("非法网络地址：{error}"))?;
    let scheme = url.scheme();
    let is_plaintext_variant = schemes
        .iter()
        .any(|secure| plaintext_scheme(secure) == Some(scheme));
    if !schemes.contains(&scheme) && !is_plaintext_variant {
        return Err(format!("不允许的网络协议：{scheme}"));
    }
    let host = url
        .host_str()
        .ok_or("网络地址缺少主机名")?
        .to_ascii_lowercase();
    let local_permitted = is_loopback_host(&host)
        && spec.permissions.iter().any(|value| value == "localNetwork");
    // 私有局域网明文仅放行 HTTP（不放行 ws://），且限定为用户配置的同主机 IP。
    let lan_http_permitted = scheme == "http"
        && spec.allow_private_lan
        && is_private_lan_ip_host(&host)
        && host_matches_allowlist(&spec.allowed_hosts, &host);
    if !schemes.contains(&scheme) && !local_permitted && !lan_http_permitted {
        // 明文 http/ws 仅对本机回环（声明 localNetwork）或宿主显式授权的同主机私有局域网 HTTP 放行。
        return Err(format!("不允许的网络协议：{scheme}"));
    }
    if local_permitted {
        if let Some(port) = url.port_or_known_default() {
            if RESERVED_LOCAL_PORTS.contains(&port)
                || crate::obs_overlay::is_obs_overlay_port(port)
            {
                return Err(format!("不允许插件访问应用保留端口：{port}"));
            }
        }
        // 本机端口由用户自己掌控，回环主机不要求出现在 allowedHosts。
        return Ok(url);
    }
    if !host_matches_allowlist(&spec.allowed_hosts, &host) {
        return Err(format!("插件无权访问主机：{host}"));
    }
    Ok(url)
}

fn deadline_expired(deadline: &Arc<Deadline>) -> bool {
    deadline.expired()
}

fn stop_reason(cancelled: &Arc<CancellationFlag>, deadline: &Arc<Deadline>) -> String {
    if cancelled.load(Ordering::Relaxed) {
        "SDK_RUNTIME_CANCELLED".into()
    } else if deadline_expired(deadline) {
        "SDK_RUNTIME_TIMEOUT".into()
    } else {
        "SDK_RUNTIME_STOPPED".into()
    }
}

async fn wait_for_stop(cancelled: Arc<CancellationFlag>, deadline: Arc<Deadline>) {
    tokio::select! {
        biased;
        _ = cancelled.cancelled() => {},
        _ = deadline.elapsed() => {},
    }
}

/// 网络类宿主 API 的准入：`network`（外部 HTTPS/WSS）或 `localNetwork`（回环明文）任一即可，
/// 具体主机与协议限制由 `parse_allowed_url` 决定。
fn require_network_permission(spec: &PluginRuntimeSpec) -> Result<(), String> {
    if spec
        .permissions
        .iter()
        .any(|value| value == "network" || value == "localNetwork")
    {
        Ok(())
    } else {
        Err("插件未声明 network 权限".into())
    }
}

#[derive(Clone)]
enum RequestBody {
    Bytes(Vec<u8>),
    Input(PathBuf),
}

fn request_body(
    payload: &Value,
    inputs: &HashMap<String, PathBuf>,
    pending_request_bodies: &mut HashMap<String, Vec<u8>>,
) -> Result<Option<RequestBody>, String> {
    if let Some(id) = payload.get("bodyBufferId").and_then(Value::as_str) {
        return pending_request_bodies
            .remove(id)
            .map(RequestBody::Bytes)
            .map(Some)
            .ok_or_else(|| "无效或已使用的请求体句柄".into());
    }
    if let Some(id) = payload.get("inputId").and_then(Value::as_str) {
        let path = inputs.get(id).ok_or("无效或过期的输入句柄")?;
        return Ok(Some(RequestBody::Input(path.clone())));
    }
    if let Some(value) = payload.get("bodyBase64").and_then(Value::as_str) {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(value)
            .map_err(|error| error.to_string())?;
        if decoded.len() > MAX_REQUEST_BODY_BYTES {
            return Err("请求体超过 16 MiB 限制".into());
        }
        return Ok(Some(RequestBody::Bytes(decoded)));
    }
    if let Some(value) = payload.get("bodyBytes") {
        let bytes = value_bytes(value)?;
        if bytes.len() > MAX_REQUEST_BODY_BYTES {
            return Err("请求体超过 16 MiB 限制".into());
        }
        return Ok(Some(RequestBody::Bytes(bytes)));
    }
    if let Some(value) = payload.get("bodyText").and_then(Value::as_str) {
        if value.len() > MAX_REQUEST_BODY_BYTES {
            return Err("请求体超过 16 MiB 限制".into());
        }
        return Ok(Some(RequestBody::Bytes(value.as_bytes().to_vec())));
    }
    Ok(None)
}

const FETCH_REDIRECT_STATUSES: &[reqwest::StatusCode] = &[
    reqwest::StatusCode::MOVED_PERMANENTLY,
    reqwest::StatusCode::FOUND,
    reqwest::StatusCode::SEE_OTHER,
    reqwest::StatusCode::TEMPORARY_REDIRECT,
    reqwest::StatusCode::PERMANENT_REDIRECT,
];

const FETCH_BODY_HEADERS: &[&str] = &[
    "content-encoding",
    "content-language",
    "content-location",
    "content-type",
    "content-length",
    "transfer-encoding",
];

const CROSS_ORIGIN_CREDENTIAL_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "cookie2",
    "x-api-key",
    "x-goog-api-key",
    "api-key",
    "x-auth-token",
];

fn prepare_fetch_redirect(
    spec: &PluginRuntimeSpec,
    status: reqwest::StatusCode,
    current_url: &Url,
    location: Option<&reqwest::header::HeaderValue>,
    method: &mut reqwest::Method,
    headers: &mut serde_json::Map<String, Value>,
    body: &mut Option<RequestBody>,
) -> Result<Option<Url>, String> {
    if !FETCH_REDIRECT_STATUSES.contains(&status) {
        return Ok(None);
    }
    let location = location
        .ok_or("HTTP 重定向缺少 Location")?
        .to_str()
        .map_err(|error| error.to_string())?;
    let joined = current_url
        .join(location)
        .map_err(|error| error.to_string())?;
    // 每一跳都重新经过协议、回环权限与 allowedHosts 校验，不能信任 Location。
    let next_url = parse_allowed_url(spec, joined.as_str(), &["https"])?;
    // 禁止外部 HTTPS 重定向降级到明文 HTTP 或跳转到本机/内网地址；
    // 局域网 HTTPS 同样禁止降级到明文 HTTP；非回环地址禁止跳转到本机回环（防止 SSRF / 协议降级）。
    let current_is_loopback = current_url.host_str().is_some_and(is_loopback_host);
    let current_is_lan =
        spec.allow_private_lan && current_url.host_str().is_some_and(is_private_lan_ip_host);
    let next_is_loopback = next_url.host_str().is_some_and(is_loopback_host);
    let next_is_lan = next_url.host_str().is_some_and(is_private_lan_ip_host);
    let public_to_insecure_or_private = !current_is_loopback
        && !current_is_lan
        && (next_url.scheme() != "https" || next_is_loopback || next_is_lan);
    let lan_https_downgrade =
        current_is_lan && current_url.scheme() == "https" && next_url.scheme() != "https";
    let non_loopback_to_loopback = !current_is_loopback && next_is_loopback;
    if public_to_insecure_or_private || lan_https_downgrade || non_loopback_to_loopback {
        return Err("不允许从外部地址重定向到明文或内网地址".into());
    }

    let switches_to_get = ((status == reqwest::StatusCode::MOVED_PERMANENTLY
        || status == reqwest::StatusCode::FOUND)
        && *method == reqwest::Method::POST)
        || (status == reqwest::StatusCode::SEE_OTHER
            && *method != reqwest::Method::GET
            && *method != reqwest::Method::HEAD);
    if switches_to_get {
        *method = reqwest::Method::GET;
        *body = None;
        remove_headers(headers, FETCH_BODY_HEADERS);
    }
    if !same_origin(current_url, &next_url) {
        remove_headers(headers, CROSS_ORIGIN_CREDENTIAL_HEADERS);
    }
    Ok(Some(next_url))
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

fn remove_headers(headers: &mut serde_json::Map<String, Value>, names: &[&str]) {
    headers.retain(|name, _| {
        !names
            .iter()
            .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
    });
}

fn response_headers(response: &reqwest::Response) -> serde_json::Map<String, Value> {
    response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                Value::String(value.to_str().unwrap_or_default().to_string()),
            )
        })
        .collect()
}

fn media_mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "ogg" => "audio/ogg",
        "m4a" | "mp4" => "audio/mp4",
        "flac" => "audio/flac",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    }
}

fn safe_log_level(value: Option<&str>) -> &'static str {
    match value {
        Some("warn") => "warn",
        Some("error") => "error",
        _ => "info",
    }
}

fn sanitize_runtime_message(value: Option<&Value>) -> String {
    redact(value.and_then(Value::as_str).unwrap_or_default())
        .chars()
        .take(160)
        .collect()
}

fn safe_identifier(value: Option<&str>) -> String {
    value
        .unwrap_or("sdk.runtime")
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | ':')
        })
        .take(96)
        .collect()
}

fn sanitize_runtime_metadata(value: &Value) -> Value {
    let Some(object) = value.as_object() else {
        return Value::Null;
    };
    let mut result = serde_json::Map::new();
    for key in [
        "event",
        "modelId",
        "stage",
        "durationMs",
        "bytes",
        "chars",
        "errorCode",
        "taskId",
    ] {
        let Some(value) = object.get(key) else {
            continue;
        };
        let safe = match value {
            Value::String(value) => Value::String(value.chars().take(160).collect()),
            Value::Number(_) | Value::Bool(_) | Value::Null => value.clone(),
            _ => continue,
        };
        result.insert(key.into(), safe);
    }
    Value::Object(result)
}

fn payload_bytes(payload: &Value) -> Result<Vec<u8>, String> {
    value_bytes(payload.get("value").unwrap_or(payload))
}

fn value_bytes(value: &Value) -> Result<Vec<u8>, String> {
    if let Some(value) = value.as_str() {
        return Ok(value.as_bytes().to_vec());
    }
    let array = value.as_array().ok_or("值必须是字符串或字节数组")?;
    array
        .iter()
        .map(|value| {
            value
                .as_u64()
                .filter(|value| *value <= 255)
                .map(|value| value as u8)
                .ok_or_else(|| "字节数组包含非法值".to_string())
        })
        .collect()
}

fn storage_key(payload: &Value) -> Result<String, String> {
    let key = payload
        .get("key")
        .and_then(Value::as_str)
        .ok_or("存储操作缺少 key")?;
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return Err("存储 key 只能包含 ASCII 字母、数字、点、横线和下划线".into());
    }
    Ok(key.to_string())
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn redact(message: &str) -> String {
    let mut result = message.to_string();
    for marker in [
        "authorization",
        "bearer ",
        "cookie",
        "token",
        "secret",
        "password",
        "api-key",
        "api_key",
        "apikey",
        "access-key",
        "access_key",
        "sk-",
    ] {
        if result.to_ascii_lowercase().contains(marker) {
            result = "[日志包含敏感字段，已脱敏]".into();
            break;
        }
    }
    result
}

fn js_error(error: impl std::fmt::Display) -> String {
    format!("JavaScript 插件执行失败：{error}")
}

fn js_error_with_context(ctx: &Ctx<'_>, error: JsError) -> String {
    format!(
        "JavaScript 插件执行失败：{}",
        CaughtError::from_error(ctx, error)
    )
}

/// 把一条宿主事件交给 SDK 侧的分发器（它负责 resolve setTimeout / HTTP 流 / WebSocket）。
///
/// 没有 SDK bundle 的运行时不会注册这个全局；那种情况下本来也产生不了宿主事件，
/// 直接跳过即可，不该因此报错。
/// 插件 storage 落盘用的临时文件路径。
///
/// 必须每次唯一：同一个插件可能同时跑着多个运行时（例如听写与实时字幕各持一个），
/// 固定用 `storage.json.tmp` 会让它们互相覆盖对方写了一半的内容，而且先完成的一方
/// rename 之后，另一方的 rename 会因源文件已消失而失败。
fn storage_temp_path(data_dir: &Path) -> PathBuf {
    data_dir.join(format!("storage.json.{}.tmp", uuid::Uuid::new_v4()))
}

fn dispatch_sdk_host_event_in<'js>(ctx: &Ctx<'js>, event: &Value) -> Result<(), String> {
    let Ok(dispatcher) = ctx
        .globals()
        .get::<_, Function>("__sayitDispatchHostEventJson")
    else {
        return Ok(());
    };
    dispatcher
        .call::<_, ()>((serde_json::to_string(event).map_err(|error| error.to_string())?,))
        .map_err(|error| js_error_with_context(ctx, error))
}

/// 驱动一个 Promise 直到 settle：既跑 QuickJS 的 job queue，也把宿主事件投递回 JS。
///
/// 抽成自由函数是因为**初始化阶段还没有 `Self`**。模块求值与 `__sayitInitialize` 原本用
/// 裸 `promise.finish()`，它只驱动 job queue、不投递宿主事件，job queue 跑空而 Promise
/// 仍 pending 时直接返回 `Error::WouldBlock`。插件作者按常规 JS 写法在 `initialize()` 里
/// `await new Promise(r => setTimeout(r, 300))` 退避重试、或建 WebSocket 握手就必然踩中，
/// 用户只会看到无从排查的「JavaScript 插件执行失败」，该供应商的听写/字幕/翻译/LLM 全挂。
///
/// `notify_provider` 控制是否顺带调用插件自己的 `onHostEvent`：模块求值阶段
/// `__sayitProvider` 还不存在，这时只能分发给 SDK，不能回调插件。
fn pump_promise<'js, T: rquickjs::FromJs<'js>>(
    ctx: &Ctx<'js>,
    promise: Promise<'js>,
    host: &Arc<Mutex<HostState>>,
    cancelled: &Arc<CancellationFlag>,
    deadline: &Arc<Deadline>,
    notify_provider: bool,
) -> Result<T, String> {
    loop {
        if let Some(result) = promise.result::<T>() {
            return result.map_err(|error| js_error_with_context(ctx, error));
        }
        let mut progressed = false;
        while ctx.execute_pending_job() {
            progressed = true;
        }
        let events = host
            .lock()
            .map_err(|_| "宿主状态锁定失败")?
            .take_host_events();
        for event in events {
            progressed = true;
            dispatch_sdk_host_event_in(ctx, &event)?;
            if !notify_provider {
                continue;
            }
            let call: Function = ctx.globals().get("__sayitInvoke").map_err(js_error)?;
            let callback: Promise = call
                .call((
                    "onHostEvent",
                    serde_json::to_string(&event).map_err(|error| error.to_string())?,
                ))
                .map_err(|error| js_error_with_context(ctx, error))?;
            callback
                .finish::<String>()
                .map_err(|error| js_error_with_context(ctx, error))?;
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err("插件操作已取消".into());
        }
        if deadline.expired() {
            return Err("插件操作超时".into());
        }
        if !progressed {
            let wake = host
                .lock()
                .map_err(|_| "宿主状态锁定失败")?
                .ws_events_tx
                .wake
                .clone();
            let cancelled = cancelled.clone();
            let deadline = deadline.clone();
            // 仅在真正等待外部事件时挂起；QuickJS 的可运行 jobs 已在上面排空。
            // I/O Future 仍由 Tokio 执行，不把网络栈嵌回解释器调用栈。
            wait_for_host_io(async move {
                tokio::select! {
                    _ = wake.notified() => {},
                    _ = wait_for_stop(cancelled, deadline) => {},
                }
                Ok(())
            })?;
        }
    }
}

/// 静态启动脚本与 SDK bundle 的进程级 QuickJS 字节码缓存：避免每次新建运行时都重新词法/语法解析
/// 数百 KB 的内置脚本，同时每次执行仍在独立 Context 内完成，保持完全隔离。
static BC_QUICKJS_RUNTIME_BOOTSTRAP: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static BC_AI_SDK_CAPABILITIES_BUNDLE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static BC_AI_SDK_LLM_BUNDLE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static BC_AI_SDK_LLM_MODULES_BUNDLE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static BC_AI_SDK_BOOTSTRAP: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static BC_HOST_BOOTSTRAP: OnceLock<Option<Vec<u8>>> = OnceLock::new();

/// 在独立的无中断 QuickJS 运行时内把全局严格模式脚本预编译为字节码。
/// 独立运行时确保预编译不会受到首个调用方超时或取消标志的影响。
fn compile_script_bytecode(name: &str, source: &str) -> Option<Vec<u8>> {
    let rt = Runtime::new().ok()?;
    rt.set_memory_limit(MAX_MEMORY_BYTES);
    rt.set_max_stack_size(MAX_STACK_BYTES);
    let ctx = Context::full(&rt).ok()?;
    let c_src = std::ffi::CString::new(source).ok()?;
    let c_name = std::ffi::CString::new(name).ok()?;
    ctx.with(|ctx| unsafe {
        let raw_ctx = ctx.as_raw().as_ptr();
        let flags = (rquickjs::qjs::JS_EVAL_TYPE_GLOBAL
            | rquickjs::qjs::JS_EVAL_FLAG_STRICT
            | rquickjs::qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32;
        let compiled = rquickjs::qjs::JS_Eval(
            raw_ctx,
            c_src.as_ptr(),
            source.len() as _,
            c_name.as_ptr(),
            flags,
        );
        if rquickjs::qjs::JS_IsException(compiled) {
            let _ = ctx.catch();
            return None;
        }
        let mut size = std::mem::MaybeUninit::uninit();
        let buf = rquickjs::qjs::JS_WriteObject(
            raw_ctx,
            size.as_mut_ptr(),
            compiled,
            rquickjs::qjs::JS_WRITE_OBJ_BYTECODE as i32,
        );
        rquickjs::qjs::JS_FreeValue(raw_ctx, compiled);
        if buf.is_null() {
            let _ = ctx.catch();
            return None;
        }
        let len = size.assume_init() as usize;
        let bytes = std::slice::from_raw_parts(buf, len).to_vec();
        rquickjs::qjs::js_free(raw_ctx, buf.cast());
        Some(bytes)
    })
}

fn eval_cached_script(
    ctx: &Ctx<'_>,
    cache: &OnceLock<Option<Vec<u8>>>,
    name: &str,
    source: &str,
) -> Result<(), String> {
    let bytecode = cache.get_or_init(|| compile_script_bytecode(name, source));
    let Some(bytes) = bytecode.as_deref() else {
        return ctx
            .eval::<(), _>(source)
            .map_err(|error| js_error_with_context(ctx, error));
    };
    unsafe {
        let raw_ctx = ctx.as_raw().as_ptr();
        let obj = rquickjs::qjs::JS_ReadObject(
            raw_ctx,
            bytes.as_ptr(),
            bytes.len() as _,
            rquickjs::qjs::JS_READ_OBJ_BYTECODE as i32,
        );
        if rquickjs::qjs::JS_IsException(obj) {
            return Err(js_error_with_context(ctx, JsError::Exception));
        }
        // JS_EvalFunction 始终接管并释放 obj 的引用计数（含异常路径）。
        let res = rquickjs::qjs::JS_EvalFunction(raw_ctx, obj);
        if rquickjs::qjs::JS_IsException(res) {
            return Err(js_error_with_context(ctx, JsError::Exception));
        }
        rquickjs::qjs::JS_FreeValue(raw_ctx, res);
    }
    Ok(())
}

const HOST_BOOTSTRAP: &str = r#"
(() => {
  const rawHostCall = globalThis.__sayitHostCall;
  delete globalThis.__sayitHostCall;
  delete globalThis.__sayitHostStoreRequestBody;
  delete globalThis.__sayitHostReadMediaChunk;
  const call = (operation, payload = {}) => {
    const response = JSON.parse(rawHostCall(operation, JSON.stringify(payload)));
    if (!response.ok) throw new Error(response.error || `宿主调用失败：${operation}`);
    return response.value;
  };
  const bytes = value => Array.from(value instanceof Uint8Array ? value : new Uint8Array(value));
  globalThis.__sayitHost = Object.freeze({
    http: Object.freeze({ request: options => call('http.request', options) }),
    websocket: Object.freeze({
      open: options => call('websocket.open', options),
      send: (connectionId, data) => typeof data === 'string'
        ? call('websocket.send', { connectionId, text: data })
        : call('websocket.send', { connectionId, bytes: bytes(data) }),
      close: connectionId => call('websocket.close', { connectionId }),
    }),
    base64: Object.freeze({ encode: value => call('base64.encode', { value: bytes(value) }), decode: value => new Uint8Array(call('base64.decode', { value })) }),
    text: Object.freeze({ decodeUtf8: value => call('text.decodeUtf8', { value: bytes(value) }) }),
    crypto: Object.freeze({
      randomBytes: size => new Uint8Array(call('crypto.randomBytes', { size })),
      sha256: value => call('crypto.sha256', { value: typeof value === 'string' ? value : bytes(value) }),
      hmacSha256: (key, data) => call('crypto.hmacSha256', { key: typeof key === 'string' ? key : bytes(key), data: typeof data === 'string' ? data : bytes(data) }),
    }),
    time: Object.freeze({ now: () => call('time.now'), sleep: millis => call('time.sleep', { millis }) }),
    storage: Object.freeze({ get: key => call('storage.get', { key }), set: (key, value) => call('storage.set', { key, value }), delete: key => call('storage.delete', { key }) }),
    resource: Object.freeze({ readBytes: path => new Uint8Array(call('resource.readBytes', { path })), readText: path => call('resource.readText', { path }) }),
    cancellation: Object.freeze({ isCancelled: () => call('cancel.isCancelled') }),
    emit: event => {
      globalThis.__sayitPluginCapabilities?.handleProviderEvent(event);
      globalThis.__sayitPluginLlm?.handleProviderEvent(event);
      return call('emit', { event });
    },
    credentials: Object.freeze({ get: field => call('plugin.credential.get', { field }) }),
    log: (level, message) => call('log', { level, message: String(message) }),
  });
  // QuickJS 不内置浏览器的 TextDecoder。这里仅补齐 UTF-8 兼容层；新插件应优先使用 host.text.decodeUtf8。
  if (typeof globalThis.TextDecoder !== 'function') {
    globalThis.TextDecoder = class TextDecoder {
      constructor(label = 'utf-8') {
        if (!/^utf-?8$/i.test(String(label))) throw new RangeError('仅支持 UTF-8 TextDecoder');
      }
      decode(value = new Uint8Array()) {
        return globalThis.__sayitHost.text.decodeUtf8(value);
      }
    };
  }
  globalThis.__sayitInitialize = async requestJson => {
    const request = JSON.parse(requestJson);
    if (typeof globalThis.__sayitProvider.initialize === 'function') await globalThis.__sayitProvider.initialize(request);
    return 'null';
  };
  globalThis.__sayitInvoke = async (method, payloadJson) => {
    const fn = globalThis.__sayitProvider[method];
    if (typeof fn !== 'function') {
      if (method === 'onHostEvent') return 'null';
      throw new Error(`插件未实现 ${method}`);
    }
    const value = await fn.call(globalThis.__sayitProvider, JSON.parse(payloadJson));
    return JSON.stringify(value === undefined ? null : value);
  };
  globalThis.__sayitAudio = async audio => {
    const fn = globalThis.__sayitProvider.realtimeAudio;
    if (typeof fn !== 'function') throw new Error('插件未实现 realtimeAudio');
    await fn.call(globalThis.__sayitProvider, audio);
    return 'null';
  };
  globalThis.__sayitRegisterPluginCapabilities = (sourceNamespace, definitionsJson) => {
    const definitions = JSON.parse(definitionsJson);
    const factory = globalThis.__sayitAiSdkCapabilities?.createSayItPluginCapabilityRuntime;
    if (typeof factory !== 'function') throw new Error('AI SDK bundle 缺少 Plugin API v5 adapter');
    const capabilities = definitions.filter(definition => definition.kind !== 'llm');
    if (capabilities.length > 0) {
      globalThis.__sayitPluginCapabilities = factory(
        globalThis.__sayitCreateRuntimeContext(), sourceNamespace, capabilities,
        globalThis.__sayitProvider,
      );
    }
    const llmDefinitions = definitions.filter(definition => definition.kind === 'llm');
    if (llmDefinitions.length > 0) {
      const llmFactory = globalThis.__sayitAiSdkLlmModules?.createSayItPluginLlmRuntime;
      if (typeof llmFactory !== 'function') throw new Error('AI SDK bundle 缺少 Plugin LLM adapter');
      globalThis.__sayitPluginLlm = llmFactory(
        globalThis.__sayitCreateRuntimeContext(), sourceNamespace, llmDefinitions,
        globalThis.__sayitProvider,
      );
    }
  };
  globalThis.__sayitPluginCapabilityExecute = async (moduleId, payloadJson, requestId, timeoutMs) => {
    if (!globalThis.__sayitPluginCapabilities) throw new Error('插件 capability 尚未注册');
    const value = await globalThis.__sayitPluginCapabilities.execute(
      moduleId,
      JSON.parse(payloadJson),
      { requestId, timeoutMs },
    );
    return JSON.stringify(value === undefined ? null : value);
  };
  globalThis.__sayitPluginCapabilityOpen = async (moduleId, payloadJson, requestId) => {
    if (!globalThis.__sayitPluginCapabilities) throw new Error('插件 capability 尚未注册');
    if (globalThis.__sayitPluginCapabilitySession) throw new Error('插件 realtime session 已存在');
    // 注意：SDK 里 openSession 的 timeoutMs 是"从 open() 起整段会话的强制超时"，
    // 不会随后续 send/finish 活动续期；宿主等待 open() 握手完成的等待时长由 Rust 侧
    // 独立的 self.deadline watchdog 负责（调用方仍会传第四个参数，这里不接收/不转发），
    // 不能当成会话生命周期上限转发进去，否则长时间实时听写会在固定时长后被硬切断。
    // 真正的会话生命周期上限交给 finish()/close() 自然驱动结束。
    globalThis.__sayitPluginCapabilitySession = await globalThis.__sayitPluginCapabilities.openSession(
      moduleId,
      JSON.parse(payloadJson),
      { requestId },
    );
    return 'null';
  };
  globalThis.__sayitPluginCapabilitySendAudio = async audio => {
    if (!globalThis.__sayitPluginCapabilitySession) throw new Error('插件 realtime session 尚未打开');
    await globalThis.__sayitPluginCapabilitySession.send({ bytes: audio });
    return 'null';
  };
  globalThis.__sayitPluginCapabilityFinish = async () => {
    if (!globalThis.__sayitPluginCapabilitySession) throw new Error('插件 realtime session 尚未打开');
    const session = globalThis.__sayitPluginCapabilitySession;
    const value = await session.finish();
    globalThis.__sayitPluginCapabilitySession = undefined;
    return JSON.stringify(value === undefined ? null : value);
  };
  globalThis.__sayitPluginCapabilityClose = async () => {
    const session = globalThis.__sayitPluginCapabilitySession;
    globalThis.__sayitPluginCapabilitySession = undefined;
    await session?.close();
    return 'null';
  };
  globalThis.__sayitPluginLlmExecute = async (moduleId, payloadJson, requestId, streaming, timeoutMs) => {
    if (!globalThis.__sayitPluginLlm) throw new Error('插件 LLM module 尚未注册');
    const events = [];
    const value = await globalThis.__sayitPluginLlm.execute(
      moduleId, JSON.parse(payloadJson),
      { requestId, timeoutMs, mode: streaming ? 'event-stream' : 'request-response', onEvent: event => {
        events.push(event);
        globalThis.__sayitHost.emit({ type: 'llm', requestId, event });
      } },
    );
    return JSON.stringify({ ...value, events });
  };
  globalThis.__sayitPluginLlmDiscover = async (moduleId, requestId, timeoutMs) => {
    if (!globalThis.__sayitPluginLlm) throw new Error('插件 LLM module 尚未注册');
    const value = await globalThis.__sayitPluginLlm.discover(moduleId, { requestId, timeoutMs });
    return JSON.stringify(value);
  };
  globalThis.__sayitPluginLlmCancel = requestId => {
    globalThis.__sayitPluginLlm?.cancel(requestId);
  };
  globalThis.__sayitDisposePluginModules = async sourceNamespace => {
    await globalThis.__sayitPluginCapabilitySession?.close();
    globalThis.__sayitPluginCapabilitySession = undefined;
    if (globalThis.__sayitPluginCapabilities) {
      await globalThis.__sayitPluginCapabilities.unregisterSource(sourceNamespace);
      await globalThis.__sayitPluginCapabilities.dispose();
      globalThis.__sayitPluginCapabilities = undefined;
    }
    if (globalThis.__sayitPluginLlm) {
      await globalThis.__sayitPluginLlm.drainSource(sourceNamespace);
      await globalThis.__sayitPluginLlm.unregisterSource(sourceNamespace);
      await globalThis.__sayitPluginLlm.dispose();
      globalThis.__sayitPluginLlm = undefined;
    }
    return 'null';
  };
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_io_runs_outside_the_calling_thread() {
        let caller = std::thread::current().id();
        let worker = wait_for_host_io(async move { Ok(std::thread::current().id()) }).unwrap();
        assert_ne!(worker, caller);
    }

    #[test]
    fn quickjs_worker_has_a_dedicated_named_thread() {
        let caller = std::thread::current().id();
        let result = spawn_js_worker("test", || {
            (
                std::thread::current().id(),
                std::thread::current()
                    .name()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .unwrap()
        .blocking_recv()
        .unwrap();
        assert_ne!(result.0, caller);
        assert!(result.1.starts_with("sayit-js-test-"), "{}", result.1);
    }

    fn fixture(
        source: &str,
        helper: Option<&str>,
    ) -> (PathBuf, PluginRuntimeSpec, ProviderProfile) {
        let root = std::env::temp_dir().join(format!("sayit-js-runtime-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("connector")).unwrap();
        std::fs::write(root.join("connector/index.js"), source).unwrap();
        if let Some(helper) = helper {
            std::fs::write(root.join("connector/helper.js"), helper).unwrap();
        }
        let spec = PluginRuntimeSpec {
            plugin_id: format!("test-{}", uuid::Uuid::new_v4()),
            source_namespace: "test".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: root.clone(),
            entrypoint: root.join("connector/index.js"),
            permissions: vec![],
            allowed_hosts: vec![],
            browser_session: None,
            data_dir: root.join("data"),
            trust: "unsigned".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: false,
        };
        let profile = ProviderProfile {
            keep_loaded: false,
            id: "test-provider".into(),
            kind: "plugin:test".into(),
            display_name: "Test".into(),
            auth_kind: "none".into(),
            capabilities: vec!["asr".into()],
            enabled: true,
            config: json!({}),
            config_fields: vec![],
            actions: vec![],
        };
        (root, spec, profile)
    }

    #[test]
    fn host_whitelist_distinguishes_exact_and_subdomain_rules() {
        let spec = PluginRuntimeSpec {
            plugin_id: "test".into(),
            source_namespace: "test".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: PathBuf::new(),
            entrypoint: PathBuf::new(),
            permissions: vec!["network".into()],
            allowed_hosts: vec!["api.example.com".into(), "*.vendor.test".into()],
            browser_session: None,
            data_dir: PathBuf::new(),
            trust: "unsigned".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: false,
        };
        assert!(parse_allowed_url(&spec, "https://api.example.com/v1", &["https"]).is_ok());
        assert!(parse_allowed_url(&spec, "wss://live.vendor.test/ws", &["wss"]).is_ok());
        assert!(parse_allowed_url(&spec, "https://vendor.test", &["https"]).is_err());
        assert!(parse_allowed_url(&spec, "https://evil.example.com", &["https"]).is_err());
        // 未声明 localNetwork：回环明文协议保持拒绝。
        assert!(parse_allowed_url(&spec, "ws://127.0.0.1:8000/ws", &["wss"]).is_err());
        assert!(parse_allowed_url(&spec, "http://localhost:8000", &["https"]).is_err());
    }

    fn redirect_spec() -> PluginRuntimeSpec {
        PluginRuntimeSpec {
            plugin_id: "redirect-test".into(),
            source_namespace: "redirect-test".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: PathBuf::new(),
            entrypoint: PathBuf::new(),
            permissions: vec!["network".into()],
            allowed_hosts: vec!["api.example.com".into(), "upload.example.com".into()],
            browser_session: None,
            data_dir: PathBuf::new(),
            trust: "unsigned".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: false,
        }
    }

    fn redirect_location(value: &'static str) -> reqwest::header::HeaderValue {
        reqwest::header::HeaderValue::from_static(value)
    }

    #[test]
    fn fetch_redirect_only_follows_standard_redirect_statuses() {
        let spec = redirect_spec();
        let current = Url::parse("https://api.example.com/v1/jobs").unwrap();
        let location = redirect_location("/v1/result");
        let mut method = reqwest::Method::POST;
        let mut headers = serde_json::Map::from_iter([
            ("Content-Type".into(), json!("application/json")),
            ("Authorization".into(), json!("Bearer test")),
        ]);
        let mut body = Some(RequestBody::Bytes(b"payload".to_vec()));

        let redirected = prepare_fetch_redirect(
            &spec,
            reqwest::StatusCode::NOT_MODIFIED,
            &current,
            Some(&location),
            &mut method,
            &mut headers,
            &mut body,
        )
        .unwrap();

        assert!(redirected.is_none());
        assert_eq!(method, reqwest::Method::POST);
        assert!(body.is_some());
        assert!(headers.contains_key("Content-Type"));
        assert!(headers.contains_key("Authorization"));
    }

    #[test]
    fn fetch_redirect_rewrites_post_and_see_other_but_preserves_307_and_308() {
        let spec = redirect_spec();
        let current = Url::parse("https://api.example.com/v1/jobs").unwrap();
        let location = redirect_location("/v1/result");

        for status in [
            reqwest::StatusCode::MOVED_PERMANENTLY,
            reqwest::StatusCode::FOUND,
        ] {
            let mut method = reqwest::Method::POST;
            let mut headers = serde_json::Map::from_iter([
                ("Content-Type".into(), json!("application/json")),
                ("CONTENT-LENGTH".into(), json!("7")),
                ("X-Request-Id".into(), json!("request-1")),
            ]);
            let mut body = Some(RequestBody::Bytes(b"payload".to_vec()));
            prepare_fetch_redirect(
                &spec,
                status,
                &current,
                Some(&location),
                &mut method,
                &mut headers,
                &mut body,
            )
            .unwrap();
            assert_eq!(method, reqwest::Method::GET, "status={status}");
            assert!(body.is_none(), "status={status}");
            assert!(!headers.contains_key("Content-Type"), "status={status}");
            assert!(!headers.contains_key("CONTENT-LENGTH"), "status={status}");
            assert_eq!(headers["X-Request-Id"], "request-1");
        }

        let mut method = reqwest::Method::PUT;
        let mut headers = serde_json::Map::from_iter([(
            "Content-Type".into(),
            json!("application/octet-stream"),
        )]);
        let mut body = Some(RequestBody::Bytes(b"payload".to_vec()));
        prepare_fetch_redirect(
            &spec,
            reqwest::StatusCode::SEE_OTHER,
            &current,
            Some(&location),
            &mut method,
            &mut headers,
            &mut body,
        )
        .unwrap();
        assert_eq!(method, reqwest::Method::GET);
        assert!(body.is_none());
        assert!(headers.is_empty());

        for status in [
            reqwest::StatusCode::TEMPORARY_REDIRECT,
            reqwest::StatusCode::PERMANENT_REDIRECT,
        ] {
            let mut method = reqwest::Method::POST;
            let mut headers =
                serde_json::Map::from_iter([("Content-Type".into(), json!("application/json"))]);
            let mut body = Some(RequestBody::Bytes(b"payload".to_vec()));
            prepare_fetch_redirect(
                &spec,
                status,
                &current,
                Some(&location),
                &mut method,
                &mut headers,
                &mut body,
            )
            .unwrap();
            assert_eq!(method, reqwest::Method::POST, "status={status}");
            assert!(matches!(body, Some(RequestBody::Bytes(ref value)) if value == b"payload"));
            assert_eq!(headers["Content-Type"], "application/json");
        }
    }

    #[test]
    fn fetch_redirect_strips_cross_origin_credentials_and_rechecks_allowed_host() {
        let spec = redirect_spec();
        let current = Url::parse("https://api.example.com/v1/jobs").unwrap();
        let cross_origin = redirect_location("https://upload.example.com/result");
        let mut method = reqwest::Method::GET;
        let mut headers = serde_json::Map::from_iter([
            ("Authorization".into(), json!("Bearer test")),
            ("COOKIE".into(), json!("session=test")),
            ("Proxy-Authorization".into(), json!("Basic test")),
            ("X-Api-Key".into(), json!("test")),
            ("X-Request-Id".into(), json!("request-1")),
        ]);
        let mut body = None;
        let next = prepare_fetch_redirect(
            &spec,
            reqwest::StatusCode::TEMPORARY_REDIRECT,
            &current,
            Some(&cross_origin),
            &mut method,
            &mut headers,
            &mut body,
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.as_str(), "https://upload.example.com/result");
        assert_eq!(headers.len(), 1);
        assert_eq!(headers["X-Request-Id"], "request-1");

        let forbidden = redirect_location("https://evil.example.net/steal");
        assert!(prepare_fetch_redirect(
            &spec,
            reqwest::StatusCode::FOUND,
            &current,
            Some(&forbidden),
            &mut method,
            &mut headers,
            &mut body,
        )
        .unwrap_err()
        .contains("无权访问主机"));
    }

    #[test]
    fn local_network_permission_allows_loopback_plaintext_only() {
        let spec = PluginRuntimeSpec {
            plugin_id: "test".into(),
            source_namespace: "test".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: PathBuf::new(),
            entrypoint: PathBuf::new(),
            permissions: vec!["localNetwork".into()],
            allowed_hosts: vec![],
            browser_session: None,
            data_dir: PathBuf::new(),
            trust: "unsigned".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: false,
        };
        // 回环地址放行明文与加密协议，且无需出现在 allowedHosts。
        assert!(parse_allowed_url(&spec, "ws://127.0.0.1:8000/v1/ws", &["wss"]).is_ok());
        assert!(parse_allowed_url(&spec, "http://localhost:8000/api", &["https"]).is_ok());
        assert!(parse_allowed_url(&spec, "http://[::1]:9000", &["https"]).is_ok());
        assert!(parse_allowed_url(&spec, "https://127.0.0.1:8443", &["https"]).is_ok());
        // 非回环主机：明文一律拒绝，加密仍受 allowedHosts 约束。
        assert!(parse_allowed_url(&spec, "http://192.168.1.5:8000", &["https"]).is_err());
        assert!(parse_allowed_url(&spec, "http://0.0.0.0:8000", &["https"]).is_err());
        assert!(parse_allowed_url(&spec, "ws://my.localhost.evil:8000", &["wss"]).is_err());
        assert!(parse_allowed_url(&spec, "http://loopback.example.com", &["https"]).is_err());
        assert!(parse_allowed_url(&spec, "https://api.example.com", &["https"]).is_err());
        // 与 https/wss 无关的协议依旧拒绝。
        assert!(parse_allowed_url(&spec, "ftp://127.0.0.1", &["https"]).is_err());
    }

    #[test]
    fn custom_private_lan_http_allows_only_configured_rfc1918_host_and_blocks_ssrf() {
        assert!(validate_custom_http_endpoint("http://192.168.1.5:8000/v1").is_ok());
        assert!(validate_custom_http_endpoint("http://10.0.0.8:3000/v1").is_ok());
        assert!(validate_custom_http_endpoint("http://172.16.0.2:8080/v1").is_ok());
        assert!(validate_custom_http_endpoint("http://100.64.0.9:8000/v1").is_ok());
        assert!(validate_custom_http_endpoint("http://[fd12:3456::1]:8000/v1").is_ok());
        assert!(validate_custom_http_endpoint("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_custom_http_endpoint("https://api.example.com/v1").is_ok());
        // 公网明文 HTTP、云元数据链路本地与未指定地址均拦截。
        assert!(validate_custom_http_endpoint("http://api.example.com/v1").is_err());
        assert!(validate_custom_http_endpoint("http://8.8.8.8/v1").is_err());
        assert!(validate_custom_http_endpoint("http://169.254.169.254/latest").is_err());
        assert!(validate_custom_http_endpoint("http://0.0.0.0:8000/v1").is_err());
        assert!(validate_custom_http_endpoint("http://[::ffff:192.168.1.5]:8000/v1").is_err());

        let lan_spec = PluginRuntimeSpec {
            plugin_id: "builtin-sdk-custom".into(),
            source_namespace: "@henjicc/ai-sdk".into(),
            capabilities: vec![],
            secret_fields: vec![],
            credentials: None,
            root: PathBuf::new(),
            entrypoint: PathBuf::new(),
            permissions: vec!["network".into()],
            allowed_hosts: vec!["192.168.1.5".into()],
            browser_session: None,
            data_dir: PathBuf::new(),
            trust: "builtin".into(),
            credential_provider_id: None,
            official_signed: false,
            allow_private_lan: true,
        };
        assert!(parse_allowed_url(&lan_spec, "http://192.168.1.5:8000/v1/chat", &["https"]).is_ok());
        assert!(
            parse_allowed_url(&lan_spec, "ws://192.168.1.5:8000/v1/ws", &["wss"]).is_err(),
            "私有局域网明文仅放行 HTTP，不放行明文 WebSocket"
        );
        assert!(
            parse_allowed_url(&lan_spec, "http://192.168.1.6:8000/v1/chat", &["https"]).is_err(),
            "只放行用户配置的同主机局域网 IP"
        );
        assert!(
            parse_allowed_url(&lan_spec, "http://127.0.0.1:8000/v1", &["https"]).is_err(),
            "局域网配置不得访问本机回环"
        );
        // 私有局域网 HTTP / HTTPS 均走直连无代理，不落入代理 SSRF 拦截。
        let (_, http_proxied) =
            plugin_http_client(&lan_spec, &Url::parse("http://192.168.1.5:8000/v1").unwrap());
        let (_, https_proxied) =
            plugin_http_client(&lan_spec, &Url::parse("https://192.168.1.5:8443/v1").unwrap());
        assert!(!http_proxied);
        assert!(!https_proxied);

        // 重定向边界：放行同主机内网 HTTPS 重定向，拦截 HTTPS->HTTP 降级、外部->内网及内网->回环。
        let mut method = reqwest::Method::GET;
        let mut headers = serde_json::Map::new();
        let mut body = None;
        let lan_https_url = Url::parse("https://192.168.1.5:8443/v1").unwrap();
        let same_host_next = prepare_fetch_redirect(
            &lan_spec,
            reqwest::StatusCode::PERMANENT_REDIRECT,
            &lan_https_url,
            Some(&redirect_location("https://192.168.1.5:8443/v1/")),
            &mut method,
            &mut headers,
            &mut body,
        )
        .unwrap();
        assert_eq!(
            same_host_next.as_ref().map(Url::as_str),
            Some("https://192.168.1.5:8443/v1/")
        );
        assert!(prepare_fetch_redirect(
            &lan_spec,
            reqwest::StatusCode::MOVED_PERMANENTLY,
            &lan_https_url,
            Some(&redirect_location("http://192.168.1.5:8000/v1/")),
            &mut method,
            &mut headers,
            &mut body,
        )
        .is_err());
        let mut mixed_spec = lan_spec.clone();
        mixed_spec.allowed_hosts.push("api.example.com".into());
        mixed_spec.permissions.push("localNetwork".into());
        assert!(prepare_fetch_redirect(
            &mixed_spec,
            reqwest::StatusCode::FOUND,
            &Url::parse("https://api.example.com/v1").unwrap(),
            Some(&redirect_location("https://192.168.1.5:8443/v1")),
            &mut method,
            &mut headers,
            &mut body,
        )
        .is_err());
        assert!(prepare_fetch_redirect(
            &mixed_spec,
            reqwest::StatusCode::FOUND,
            &Url::parse("http://192.168.1.5:8000/v1").unwrap(),
            Some(&redirect_location("http://127.0.0.1:8000/v1")),
            &mut method,
            &mut headers,
            &mut body,
        )
        .is_err());
    }

    /// host.emit 失败不得弄失败整次请求。
    ///
    /// 非流式的 LLM 路径（smart_text 的一次性执行、模型发现）传的 event_tx 是 None，
    /// emit 会落回内部的 Vec，而这个 Vec 在生产路径上根本没有读取方。以前它只增不减，
    /// 累计满 1024 条之后每次 emit 都返回 Err：用了 host.emit 的插件最终都会随机报
    /// 「插件执行失败」，且重试不会好转（同一个运行时里队列不会清空）。
    #[test]
    fn emitting_more_events_than_the_queue_holds_does_not_fail_the_request() {
        let (root, spec, profile) = fixture(
            "export default host => ({ invoke(request) { for (let i = 0; i < 2000; i += 1) { host.emit({type:'event', index:i}); } return {text:'done'}; } });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(20),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();

        let result = runtime.call(
            "invoke",
            &json!({"operation":"test","payload":{}}),
            Duration::from_secs(20),
        );
        std::fs::remove_dir_all(root).unwrap();

        let result = result.expect("单向通知不得让整次请求失败");
        assert_eq!(result["text"], "done");
        // 回退队列有界，且保留的是最近的一批。
        let events = runtime.take_events();
        assert_eq!(events.len(), MAX_EVENTS);
        assert_eq!(events[MAX_EVENTS - 1]["index"], 1999);
    }

    #[test]
    fn the_fallback_event_queue_drops_the_oldest_instead_of_failing() {
        let mut events = Vec::new();
        for index in 0..(MAX_EVENTS + 10) {
            push_bounded_event(&mut events, json!({ "index": index }));
        }
        assert_eq!(events.len(), MAX_EVENTS);
        assert_eq!(events[0]["index"], 10);
        assert_eq!(events[MAX_EVENTS - 1]["index"], MAX_EVENTS + 9);
    }

    #[test]
    fn loads_relative_module_and_invokes_readable_javascript() {
        let (root, spec, profile) = fixture(
            "import { suffix } from './helper.js'; export default host => ({ invoke(request) { host.emit({type:'event', text:'ok'}); return {text: request.payload.text + suffix}; } });",
            Some("export const suffix = '-done';"),
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let result = runtime
            .call(
                "invoke",
                &json!({"operation":"test","payload":{"text":"hello"}}),
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(result["text"], "hello-done");
        assert_eq!(runtime.take_events()[0]["text"], "ok");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn provides_utf8_decoder_for_plugin_base64_data() {
        let (root, spec, profile) = fixture(
            "export default host => ({ invoke() { const bytes = host.base64.decode('5rWL6K+V'); return { text: new TextDecoder().decode(bytes), direct: host.text.decodeUtf8(bytes) }; } });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let result = runtime
            .call("invoke", &json!({}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(result["text"], "测试");
        assert_eq!(result["direct"], "测试");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// `initialize()` 里 await 一个定时器必须能正常完成。
    ///
    /// 初始化阶段原本用裸 `promise.finish()` 收敛 Promise：它只驱动 QuickJS 的 job
    /// queue，不投递宿主事件，而 `setTimeout` 正是靠 `take_host_events()` 回来的。
    /// job queue 跑空而 Promise 仍 pending，rquickjs 直接返回 `Error::WouldBlock`，
    /// 用户看到的是无从排查的「JavaScript 插件执行失败」，该供应商的听写/字幕/翻译/
    /// LLM 全部不可用。插件作者写退避重试或长连接握手就必然踩中。
    #[test]
    fn initialize_can_await_a_host_timer() {
        let (root, spec, profile) = fixture(
            "export default () => ({ \
               async initialize() { await new Promise(r => setTimeout(r, 30)); this.ready = true; }, \
               invoke() { return { ready: this.ready === true }; } \
             });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .expect("initialize 里 await setTimeout 不该失败");
        let result = runtime
            .call("invoke", &json!({}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(result["ready"], true, "initialize 必须真的跑完");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_promise_and_host_sleep_observe_cancel_and_timeout_without_polling() {
        for body in [
            "await new Promise(() => {});",
            "globalThis.__sayitHost.time.sleep(5000);",
        ] {
            for cancel in [false, true] {
                let source = format!("export default () => ({{ async invoke() {{ {body} return {{ done: true }}; }} }});");
                let (root, spec, profile) = fixture(&source, None);
                let flag = Arc::new(CancellationFlag::default());
                let runtime = JsProviderRuntime::create(
                    spec,
                    &profile,
                    Duration::from_secs(1),
                    flag.clone(),
                    HashMap::new(),
                )
                .unwrap();
                let worker = cancel.then(|| {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(20));
                        flag.store(true, Ordering::Release);
                    })
                });
                let started = Instant::now();
                let error = runtime
                    .call(
                        "invoke",
                        &Value::Null,
                        Duration::from_millis(if cancel { 1000 } else { 30 }),
                    )
                    .unwrap_err();
                assert!(started.elapsed() < Duration::from_millis(500), "{error}");
                assert!(
                    error.contains(if cancel { "取消" } else { "超时" }),
                    "{error}"
                );
                if let Some(worker) = worker {
                    worker.join().unwrap();
                }
                drop(runtime);
                std::fs::remove_dir_all(root).unwrap();
            }
        }
    }

    #[test]
    fn host_timer_notifies_an_idle_session_and_dispatches_its_callback() {
        let (root, spec, profile) = fixture(
            "export default () => ({ startTimer() { setTimeout(() => { this.ready = true; }, 20); }, status() { return this.ready === true; } });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        runtime
            .call("startTimer", &Value::Null, Duration::from_secs(5))
            .unwrap();
        let wake = runtime.host_wake.clone();
        wait_for_host_io(async move {
            tokio::time::timeout(Duration::from_secs(2), wake.notified())
                .await
                .map_err(|_| "timer did not wake".to_string())
        })
        .unwrap();
        runtime.dispatch_host_events().unwrap();
        assert_eq!(
            runtime
                .call("status", &Value::Null, Duration::from_secs(5))
                .unwrap(),
            json!(true)
        );
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn host_event_batch_limit_retains_a_wake_for_remaining_events() {
        use futures_util::FutureExt;
        let (root, spec, profile) = fixture("export default () => ({});", None);
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let mut host = runtime.host.lock().unwrap();
        for i in 0..MAX_EVENTS + 17 {
            host.ws_events_tx
                .send(json!({"type":"test", "index":i}))
                .unwrap();
        }
        assert!(runtime
            .host_events_ready()
            .notified()
            .now_or_never()
            .is_some());
        let first = host.take_host_events();
        assert_eq!(first.len(), MAX_EVENTS);
        assert!(runtime
            .host_events_ready()
            .notified()
            .now_or_never()
            .is_some());
        let tail = host.take_host_events();
        assert_eq!(tail.len(), 17);
        for (i, event) in first.into_iter().chain(tail).enumerate() {
            assert_eq!(event["index"], i);
        }
        assert!(runtime
            .host_events_ready()
            .notified()
            .now_or_never()
            .is_none());
        drop(host);
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 模块顶层 await 同样会等在定时器上。
    #[test]
    fn top_level_await_on_a_host_timer_resolves() {
        let (root, spec, profile) = fixture(
            "const delayed = await new Promise(r => setTimeout(() => r('late'), 30)); \
             export default () => ({ invoke() { return { value: delayed }; } });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .expect("顶层 await setTimeout 不该失败");
        let result = runtime
            .call("invoke", &json!({}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(result["value"], "late");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 临时文件名必须每次唯一，否则同一插件的两个运行时会互相覆盖对方写了一半的
    /// 内容，且先完成的一方 rename 之后另一方必然失败。
    #[test]
    fn storage_temp_paths_never_collide() {
        let dir = PathBuf::from("/tmp/plugin-data");
        let first = storage_temp_path(&dir);
        let second = storage_temp_path(&dir);

        assert_ne!(first, second, "两次写入不能共用同一个临时文件");
        for path in [&first, &second] {
            assert_eq!(path.parent(), Some(dir.as_path()));
            assert!(path.to_string_lossy().ends_with(".tmp"), "{path:?}");
            assert!(
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("storage.json."),
                "{path:?}"
            );
        }
    }

    /// 同一个插件可能同时跑着多个运行时（听写与实时字幕各持一个）。固定的
    /// `storage.json.tmp` 会让它们互相覆盖对方写了一半的内容，并且先完成的那一方
    /// rename 之后，另一方的 rename 会因源文件已消失而失败。
    #[test]
    fn concurrent_storage_writes_do_not_share_a_temp_file() {
        let (root, spec, profile) = fixture(
            "export default host => ({ invoke(request) { host.storage.set('k', request.payload.value); return { value: host.storage.get('k') }; } });",
            None,
        );
        let make = || {
            JsProviderRuntime::create(
                spec.clone(),
                &profile,
                Duration::from_secs(5),
                Arc::new(CancellationFlag::new(false)),
                HashMap::new(),
            )
            .unwrap()
        };
        let first = make();
        let second = make();

        for round in 0..20 {
            first
                .call(
                    "invoke",
                    &json!({"payload": {"value": format!("a{round}")}}),
                    Duration::from_secs(5),
                )
                .unwrap();
            second
                .call(
                    "invoke",
                    &json!({"payload": {"value": format!("b{round}")}}),
                    Duration::from_secs(5),
                )
                .unwrap();
        }

        // 写盘目录里不该留下任何临时残骸，storage.json 必须是完整可解析的。
        let leftovers = std::fs::read_dir(spec.data_dir.as_path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0, "不应留下临时文件");
        let saved = std::fs::read(spec.data_dir.join("storage.json")).unwrap();
        serde_json::from_slice::<Value>(&saved).expect("storage.json 必须是完整的 JSON");

        drop(first);
        drop(second);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_import_that_escapes_plugin_directory() {
        let (root, spec, profile) = fixture(
            "import '../../outside.js'; export default () => ({});",
            None,
        );
        let result = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(2),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        );
        assert!(result.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interrupts_javascript_after_deadline() {
        let (root, spec, profile) = fixture(
            "export default () => ({ invoke() { while (true) {} } });",
            None,
        );
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(2),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let result = runtime.call("invoke", &json!({}), Duration::from_millis(20));
        assert!(result.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn capability(
        module_id: &str,
        kind: &str,
        model_id: &str,
        execution_mode: &str,
    ) -> super::super::plugin_capability::PluginCapabilityManifest {
        super::super::plugin_capability::PluginCapabilityManifest {
            module_id: module_id.into(),
            kind: kind.into(),
            provider_ids: vec!["test-provider".into()],
            model_id: model_id.into(),
            operations: vec![kind.into()],
            features: vec!["streaming".into()],
            tags: vec!["scripted".into()],
            execution_modes: vec![execution_mode.into()],
            accepted_input_kinds: vec![],
            model_discovery: false,
            context_window: None,
            max_output_tokens: None,
            pricing: None,
        }
    }

    #[test]
    fn plugin_v5_adapter_executes_translation_file_asr_and_realtime_asr() {
        let (root, mut spec, profile) = fixture(
            r#"export default host => ({
                invoke(request) {
                    if (request.operation === 'translate') {
                        host.emit({type:'delta', text:'译'});
                        return {text:'译文'};
                    }
                    if (request.operation === 'transcribeFile') return {text:'文件识别'};
                    throw new Error(`unexpected ${request.operation}`);
                },
                realtimeStart() { host.emit({type:'ready'}); },
                realtimeAudio(bytes) { if (bytes.length !== 3) throw new Error('audio mismatch'); },
                realtimeFinish() {
                    host.emit({type:'final', text:'实时识别'});
                    host.emit({type:'finished'});
                    return {ack:true};
                },
                realtimeStop() {},
            });"#,
            None,
        );
        spec.source_namespace = spec.plugin_id.clone();
        spec.capabilities = vec![
            capability(
                "test-provider.translation.translate",
                "translation",
                "translate",
                "event-stream",
            ),
            capability(
                "test-provider.speech-recognition.file",
                "speech-recognition",
                "file",
                "request-response",
            ),
            capability(
                "test-provider.speech-recognition.live",
                "speech-recognition",
                "live",
                "realtime",
            ),
        ];
        let runtime = create_plugin_capability_runtime(
            spec,
            &profile,
            "scripted",
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let translated = runtime
            .execute_capability(
                "test-provider.translation.translate",
                &json!({"text":"source"}),
                "translation",
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(translated["text"], "译文");
        let file = runtime
            .execute_capability(
                "test-provider.speech-recognition.file",
                &json!({"audio":{"kind":"bytes","bytes":[1]}}),
                "file",
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(file["text"], "文件识别");
        runtime
            .open_capability_session(
                "test-provider.speech-recognition.live",
                &json!({"sampleRate":16000}),
                "live",
                Duration::from_secs(5),
            )
            .unwrap();
        runtime.send_capability_audio(vec![1, 2, 3]).unwrap();
        let live = runtime
            .finish_capability_session(Duration::from_secs(5))
            .unwrap();
        assert_eq!(live["text"], "实时识别");
        assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 被取消/超时销毁的运行时，仍然要让插件的收尾脚本跑完。
    ///
    /// 中断处理器在 `cancelled` 或超过 deadline 时立即中断，而 Drop 里跑
    /// `__sayitDisposePluginModules` 之前两者都没有重置——运行时正是因为取消或超时
    /// 才被销毁的，于是收尾在第一条语句就被打断；错误还被 `let _ =` 整个吞掉，表现为
    /// 连接、登录态与待落盘数据全部泄漏且毫无线索。
    #[test]
    fn dispose_script_runs_even_after_cancellation() {
        let (root, spec, profile) = fixture(
            "export default () => ({ invoke() { return {}; } }); \
             globalThis.__sayitDisposePluginModules = async () => { \
               await new Promise(r => setTimeout(r, 20)); \
               globalThis.__sayitHost.storage.set('disposed', 'yes'); \
               return 'null'; \
             };",
            None,
        );
        let data_dir = spec.data_dir.clone();
        let cancelled = Arc::new(CancellationFlag::new(false));
        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            cancelled.clone(),
            HashMap::new(),
        )
        .unwrap();

        // 模拟卸载/超时：先取消，再销毁。
        cancelled.store(true, Ordering::Relaxed);
        drop(runtime);

        let saved = std::fs::read(data_dir.join("storage.json")).expect("收尾脚本应当写过盘");
        let value: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(
            value["disposed"], "yes",
            "取消之后收尾脚本仍必须完整跑完：{value}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    fn registered_owner_count(namespace: &str) -> usize {
        PLUGIN_RUNTIME_OWNERS
            .0
            .lock()
            .unwrap()
            .get(namespace)
            .map(|entries| entries.len())
            .unwrap_or(0)
    }

    #[test]
    fn abandoning_invoke_cancels_worker_and_still_runs_disposal() {
        let (root, mut spec, profile) = fixture(
            "export default host => ({ async invoke() { host.emit({ready:true}); await new Promise(() => {}); } });
             globalThis.__sayitDisposePluginModules = async () => {
               globalThis.__sayitHost.storage.set('disposed', 'yes'); return 'null';
             };", None,
        );
        spec.source_namespace = format!("drop-invoke-{}", uuid::Uuid::new_v4());
        let namespace = spec.source_namespace.clone();
        let data_dir = spec.data_dir.clone();
        let flag = Arc::new(CancellationFlag::default());
        let worker_flag = flag.clone();
        crate::async_rt::block_on(async {
            let (started, ready) = tokio::sync::oneshot::channel();
            let mut started = Some(started);
            let worker = tokio::spawn(async move {
                invoke_cancellable(&spec, &profile, "test", json!({}), Duration::from_secs(60), Some(worker_flag), move |_| {
                    if let Some(started) = started.take() { let _ = started.send(()); }
                }).await
            });
            tokio::time::timeout(Duration::from_secs(2), ready).await.unwrap().unwrap();
            assert_eq!(registered_owner_count(&namespace), 1);
            worker.abort();
            assert!(worker.await.unwrap_err().is_cancelled());
        });
        assert!(flag.load(Ordering::Acquire));
        let (lock, wake) = &*PLUGIN_RUNTIME_OWNERS;
        let (owners, timeout) = wake.wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(2), |owners| {
            owners.get(&namespace).is_some_and(|entries| !entries.is_empty())
        }).unwrap();
        assert!(!timeout.timed_out());
        assert!(!owners.contains_key(&namespace));
        drop(owners);
        let saved: Value = serde_json::from_slice(&std::fs::read(data_dir.join("storage.json")).unwrap()).unwrap();
        assert_eq!(saved["disposed"], "yes");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_invoke_preserves_callers_uncancelled_flag() {
        let (root, spec, profile) = fixture("export default () => ({ invoke() { return {text:'done'}; } });", None);
        let flag = Arc::new(CancellationFlag::default());
        let result = crate::async_rt::block_on(invoke_cancellable(&spec, &profile, "test", json!({}), Duration::from_secs(2), Some(flag.clone()), |_| {})).unwrap();
        assert_eq!(result["text"], "done");
        assert!(!flag.load(Ordering::Acquire));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 卸载/停用必须能看见**正在初始化**的运行时。
    ///
    /// 所有权原本在 initialize 全跑完之后才登记，于是 `drain_plugin_namespace` 对一个
    /// 卡在初始化里的运行时返回 0：既不置 cancelled 也不等待，卸载流程紧接着
    /// `remove_dir_all` 删掉插件目录。逃逸的 QuickJS 会继续用已删除的凭据跑云端识别，
    /// 直到自己的 deadline（最长 10 分钟）。
    #[test]
    fn drain_sees_a_runtime_that_is_still_initializing() {
        let (root, mut spec, profile) = fixture(
            "export default () => ({ async initialize() { await new Promise(r => setTimeout(r, 60000)); } });",
            None,
        );
        spec.source_namespace = format!("init-drain-{}", uuid::Uuid::new_v4());
        let namespace = spec.source_namespace.clone();

        let worker = std::thread::spawn(move || {
            JsProviderRuntime::create(
                spec,
                &profile,
                Duration::from_secs(120),
                Arc::new(CancellationFlag::new(false)),
                HashMap::new(),
            )
            .map(|_| ())
        });

        // 等初始化真的开始（初始化期间就必须已经登记在册）。
        let deadline = Instant::now() + Duration::from_secs(5);
        while registered_owner_count(&namespace) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            registered_owner_count(&namespace),
            1,
            "正在初始化的运行时必须已经登记所有权，否则卸载会把它漏掉"
        );

        let cancelled = drain_plugin_namespace(&namespace, Duration::from_secs(20)).unwrap();
        assert_eq!(cancelled, 1, "drain 必须取消这个仍在初始化的运行时");
        assert_eq!(
            registered_owner_count(&namespace),
            0,
            "drain 返回时运行时必须已经释放"
        );

        assert!(
            worker.join().unwrap().is_err(),
            "被取消的初始化应当以失败返回，而不是继续跑下去"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn namespace_drain_cancels_and_waits_for_runtime_owner_drop() {
        let namespace = format!("drain-{}", uuid::Uuid::new_v4());
        let cancelled = Arc::new(CancellationFlag::new(false));
        let wake = Arc::new(tokio::sync::Notify::new());
        let owner = RuntimeOwnerRegistration::register(namespace.clone(), &cancelled, &wake).unwrap();
        let drain_namespace = namespace.clone();
        let drain = std::thread::spawn(move || {
            drain_plugin_namespace(&drain_namespace, Duration::from_secs(2))
        });
        wait_for_host_io(async move {
            tokio::time::timeout(Duration::from_secs(1), wake.notified())
                .await
                .map_err(|_| "namespace cancellation did not wake".to_string())
        })
        .unwrap();
        assert!(cancelled.load(Ordering::Relaxed));
        drop(owner);
        assert_eq!(drain.join().unwrap().unwrap(), 1);
        assert_eq!(
            drain_plugin_namespace(&namespace, Duration::ZERO).unwrap(),
            0
        );
    }

    #[test]
    fn plugin_v5_llm_uses_sdk_events_discovery_and_releases_resources() {
        let (root, mut spec, profile) = fixture(
            r#"export default host => ({
                invoke(request) {
                    if (request.operation === 'discoverModels') return [{modelId:'chat', displayName:'Chat', contextWindow:32768, maxOutputTokens:4096}];
                    if (request.operation !== 'chat') throw new Error(`unexpected ${request.operation}`);
                    host.emit({type:'reasoning', text:'思'});
                    host.emit({type:'text', text:'答'});
                    host.emit({type:'usage', data:{inputTokens:3, outputTokens:1, reasoningTokens:1, totalTokens:5}});
                    host.emit({type:'finish', finishReason:'stop'});
                    return {output:'答', reasoningOutput:'思', usage:null, finishReason:null};
                }
            });"#,
            None,
        );
        spec.source_namespace = spec.plugin_id.clone();
        let mut llm = capability("test-provider.llm.chat", "llm", "chat", "event-stream");
        llm.execution_modes.insert(0, "request-response".into());
        llm.accepted_input_kinds = vec!["text".into(), "image".into()];
        llm.features = vec!["reasoning".into(), "usage".into()];
        llm.model_discovery = true;
        spec.capabilities = vec![llm];
        let runtime = create_plugin_llm_runtime(
            spec,
            &profile,
            "llm-scripted",
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            None,
        )
        .unwrap();
        let result = runtime
            .execute_llm(
                "test-provider.llm.chat",
                &json!({
                    "providerId":"test-provider", "modelId":"chat",
                    "messages":[{"role":"user","content":"问题"}]
                }),
                "llm-scripted",
                true,
                Duration::from_secs(5),
            )
            .unwrap();
        assert_eq!(result["output"], "答");
        assert_eq!(result["reasoningOutput"], "思");
        assert_eq!(result["usage"]["totalTokens"], 5);
        assert_eq!(result["finishReason"], "stop");
        let event_types = result["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|event| event.get("type").and_then(Value::as_str))
            .collect::<Vec<_>>();
        assert_eq!(
            event_types,
            ["ReasoningToken", "Token", "Usage", "Finish", "Done"]
        );
        let discovered = runtime
            .discover_llm("test-provider.llm.chat", "discover", Duration::from_secs(5))
            .unwrap();
        assert_eq!(discovered[0]["modelId"], "chat");
        assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plugin_v5_llm_timeout_closes_host_resources() {
        let (root, mut spec, profile) = fixture(
            "export default () => ({ invoke() { return new Promise(() => {}); } });",
            None,
        );
        spec.source_namespace = spec.plugin_id.clone();
        let mut llm = capability("test-provider.llm.chat", "llm", "chat", "request-response");
        llm.accepted_input_kinds = vec!["text".into()];
        spec.capabilities = vec![llm];
        let runtime = create_plugin_llm_runtime(
            spec,
            &profile,
            "llm-timeout",
            // Runtime initialization loads the real SDK bundle and is not the
            // behavior under test. Keep the short deadline on execute_llm.
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            None,
        )
        .unwrap();
        let error = runtime
            .execute_llm(
                "test-provider.llm.chat",
                &json!({"providerId":"test-provider","modelId":"chat","messages":[]}),
                "llm-timeout",
                false,
                Duration::from_millis(30),
            )
            .unwrap_err();
        assert!(
            error.contains("超时") || error.contains("interrupted"),
            "{error}"
        );
        assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shared_builtin_credential_requires_official_signature() {
        struct FakeBailianStore;
        impl super::super::credential_store::CredentialStore for FakeBailianStore {
            fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
                let expected = CredentialKey::provider("bailian", "apiKey")?;
                if key == &expected {
                    Ok(Some("sk-shared-bailian-test".into()))
                } else {
                    Ok(None)
                }
            }
            fn set(&self, _key: &CredentialKey, _value: &str) -> Result<(), String> {
                Ok(())
            }
            fn delete(&self, _key: &CredentialKey) -> Result<(), String> {
                Ok(())
            }
        }

        let source = r#"
export default function createProvider(host) {
  return {
    ping() {
      return { key: host.credentials.get("apiKey") };
    }
  };
}
"#;
        let (root, mut spec, profile) = fixture(source, None);
        spec.secret_fields = vec!["apiKey".into()];
        spec.credential_provider_id = Some("bailian".into());
        spec.credentials = Some(
            super::super::credential_store::CredentialStoreHandle::from_store(Arc::new(
                FakeBailianStore,
            )),
        );

        // 非官方签名时必须拒绝读取共享内置凭据
        spec.official_signed = false;
        let untrusted = JsProviderRuntime::create(
            spec.clone(),
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let err = untrusted
            .call("ping", &json!({}), Duration::from_secs(5))
            .unwrap_err();
        assert!(err.contains("非官方签名"), "{err}");

        // 官方签名时读取 provider:bailian:apiKey 成功
        spec.official_signed = true;
        let official = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let out = official
            .call("ping", &json!({}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(out["key"], "sk-shared-bailian-test");

        drop(untrusted);
        drop(official);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn speech_translation_plugin_loads_without_sdk_runtime_context() {
        let source = r#"
export default function createProvider(host) {
  return {
    realtimeStart(req) {
      host.emit({ type: "ready", model: req.model });
      return { ok: true };
    },
    realtimeAudio(bytes) {
      host.emit({ type: "chunk", len: bytes.length });
    },
  };
}
"#;
        let (root, mut spec, profile) = fixture(source, None);
        let mut st = capability("official.demo.st.live", "speech-translation", "demo-live", "realtime");
        st.accepted_input_kinds = vec!["audio".into()];
        spec.capabilities = vec![st];

        let runtime = JsProviderRuntime::create(
            spec,
            &profile,
            Duration::from_secs(5),
            Arc::new(CancellationFlag::new(false)),
            HashMap::new(),
        )
        .unwrap();
        let res = runtime
            .call("realtimeStart", &json!({"model": "demo-live"}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(res["ok"], true);
        runtime.call_audio(vec![1, 2, 3, 4]).unwrap();
        let events = runtime.take_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "ready");
        assert_eq!(events[1]["len"], 4);

        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cached_bytecode_eval_compiles_once_and_runs_cleanly_across_runtimes() {
        let cache: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        let source = "globalThis.__bcTestValue = (globalThis.__bcTestValue || 0) + 41 + 1;";
        for _ in 0..3 {
            let rt = Runtime::new().unwrap();
            let ctx = Context::full(&rt).unwrap();
            ctx.with(|ctx| {
                eval_cached_script(&ctx, &cache, "bc-test.js", source).unwrap();
                let val: i32 = ctx.globals().get("__bcTestValue").unwrap();
                assert_eq!(val, 42);
            });
        }
        assert!(cache.get().and_then(|v| v.as_ref()).is_some_and(|b| !b.is_empty()));
    }

    #[test]
    fn bailian_workspace_header_sanitized_and_scoped_to_aliyuncs() {
        let (root, _, mut bailian) = fixture("export default function() { return {}; }", None);
        bailian.id = crate::providers::BAILIAN_PROVIDER_ID.into();
        bailian.config = json!({ "workspaceId": "  ws-prod-01  " });
        assert_eq!(
            sanitize_bailian_workspace(&bailian).as_deref(),
            Some("ws-prod-01")
        );

        bailian.config = json!({ "workspaceId": "ws-bad\r\nX-Injected: 1" });
        assert_eq!(sanitize_bailian_workspace(&bailian), None);

        let mut other = bailian.clone();
        other.id = "openai".into();
        other.config = json!({ "workspaceId": "ws-prod-01" });
        assert_eq!(sanitize_bailian_workspace(&other), None);
        let _ = std::fs::remove_dir_all(root);

        let dashscope = Url::parse("https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions").unwrap();
        let third_party = Url::parse("https://api.openai.com/v1/chat/completions").unwrap();
        let empty = serde_json::Map::new();
        assert_eq!(
            should_inject_bailian_workspace(&empty, &dashscope, Some("ws-prod-01")).as_deref(),
            Some("ws-prod-01")
        );
        assert_eq!(
            should_inject_bailian_workspace(&empty, &third_party, Some("ws-prod-01")),
            None
        );

        let mut existing = serde_json::Map::new();
        existing.insert("x-dashscope-workspace".into(), json!("ws-explicit"));
        assert_eq!(
            should_inject_bailian_workspace(&existing, &dashscope, Some("ws-prod-01")),
            None
        );
    }
}
