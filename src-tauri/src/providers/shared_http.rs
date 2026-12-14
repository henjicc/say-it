use std::sync::Mutex;

use hyper_util::client::proxy::matcher::Matcher;
use serde_json::{json, Value};
use tauri::http;

/// 沿着 `std::error::Error::source()` 展开完整错误链并去重，避免 `reqwest::Error` 等封装错误
/// 只显示顶层摘要而隐藏代理、TLS、DNS 或连接拒绝等真实原因。
pub(crate) fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(current) = source {
        let text = current.to_string();
        if !text.is_empty() && !parts.iter().any(|existing| existing == &text) {
            parts.push(text);
        }
        source = current.source();
    }
    parts.join(": ")
}

/// 提取 `reqwest::Error` 的非敏感结构化分类字段，供普通诊断日志记录（不含 URL 查询参数或凭据，
/// 也不会触发 `diagnostics::sanitize` 的敏感键脱敏）。
pub(crate) fn reqwest_error_diagnostics(error: &reqwest::Error) -> Value {
    json!({
        "isConnect": error.is_connect(),
        "isTimeout": error.is_timeout(),
        "isRedirect": error.is_redirect(),
        "isRequest": error.is_request(),
        "isBody": error.is_body(),
        "status": error.status().map(|s| s.as_u16()),
    })
}

/// 返回当前环境/系统代理为该 URL 匹配到的脱敏代理地址（仅 `scheme://host[:port]`，不含账密与路径）。
fn matched_proxy_summary(url: &str) -> Option<String> {
    let normalized = reqwest::Url::parse(url).ok()?;
    let uri: http::Uri = normalized.as_str().parse().ok()?;
    let intercept = Matcher::from_system().intercept(&uri)?;
    Some(sanitize_proxy_uri(intercept.uri()))
}

fn sanitize_proxy_uri(uri: &http::Uri) -> String {
    let scheme = uri.scheme_str().unwrap_or("http");
    let host = uri.host().unwrap_or("unknown");
    match uri.port_u16() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    }
}

#[derive(Debug)]
pub(crate) struct HttpSendError {
    pub(crate) error: reqwest::Error,
    pub(crate) proxy_fallback: Option<(String, reqwest::Error)>,
}

impl HttpSendError {
    pub(crate) fn format_chain(&self) -> String {
        match &self.proxy_fallback {
            Some((proxy, proxy_err)) => format!(
                "代理 {proxy} 连接失败（{}）；已尝试直连仍失败：{}",
                format_error_chain(proxy_err),
                format_error_chain(&self.error)
            ),
            None => format_error_chain(&self.error),
        }
    }

    pub(crate) fn diagnostics(&self) -> Value {
        let mut value = reqwest_error_diagnostics(&self.error);
        if let (Some(map), Some((proxy, _))) = (value.as_object_mut(), &self.proxy_fallback) {
            map.insert("proxyFallback".into(), Value::Bool(true));
            map.insert("proxy".into(), Value::String(proxy.clone()));
        }
        value
    }
}

/// 发送 GET 请求；若当前 URL 命中了环境变量或系统代理且建立代理连接失败（如本地残留/已关闭的代理端口返回
/// `os error 10061`），自动使用直连（`no_proxy`）客户端重试一次，避免国内站点被失效代理阻断。
pub(crate) async fn send_get_with_proxy_fallback(
    client: &reqwest::Client,
    direct_client: impl FnOnce() -> Result<reqwest::Client, String>,
    url: &str,
    range_offset: Option<u64>,
) -> Result<reqwest::Response, HttpSendError> {
    send_get_with_proxy_resolver(
        client,
        direct_client,
        url,
        range_offset,
        matched_proxy_summary,
    )
    .await
}

async fn send_get_with_proxy_resolver(
    client: &reqwest::Client,
    direct_client: impl FnOnce() -> Result<reqwest::Client, String>,
    url: &str,
    range_offset: Option<u64>,
    resolve_proxy: impl FnOnce(&str) -> Option<String>,
) -> Result<reqwest::Response, HttpSendError> {
    let build_req = |c: &reqwest::Client| {
        let mut req = c.get(url);
        if let Some(offset) = range_offset.filter(|value| *value > 0) {
            req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        req
    };

    match build_req(client).send().await {
        Ok(response) => Ok(response),
        Err(proxy_err) => {
            if proxy_err.is_connect() || proxy_err.is_timeout() {
                // 重定向后可能跨域名，按实际失败跳的 URL 判定是否命中代理，避免漏回退或误判。
                let failed_url = proxy_err.url().map(reqwest::Url::as_str).unwrap_or(url);
                if let Some(proxy_summary) = resolve_proxy(failed_url) {
                    match direct_client() {
                        Ok(direct) => {
                            crate::application::diagnostics::event(
                                "info",
                                "http.proxyFallbackDirect",
                                json!({
                                    "proxy": proxy_summary,
                                    "cause": reqwest_error_diagnostics(&proxy_err),
                                }),
                            );
                            return match build_req(&direct).send().await {
                                Ok(response) => Ok(response),
                                Err(direct_err) => Err(HttpSendError {
                                    error: direct_err,
                                    proxy_fallback: Some((proxy_summary, proxy_err)),
                                }),
                            };
                        }
                        Err(init_error) => {
                            crate::application::diagnostics::event(
                                "warn",
                                "http.directClientInitFailed",
                                json!({
                                    "proxy": proxy_summary,
                                    "error": init_error,
                                }),
                            );
                        }
                    }
                }
            }
            Err(HttpSendError {
                error: proxy_err,
                proxy_fallback: None,
            })
        }
    }
}

/// 进程内共用的 HTTP 客户端：同一域名的后续请求复用连接池，不必重做 TLS 握手（走代理时约 1.5 秒）。
///
/// reqwest 只在建客户端时读一次系统代理，所以每次取用都按当前系统代理比对，变了就换新客户端，
/// 用户运行中开关或切换代理后下一个请求即生效。比对用的是 reqwest 内部同一套读取逻辑；
/// 它不含代理账号密码，只改代理凭据时要重启应用才生效。
pub(crate) struct SharedHttpClient<C> {
    build: fn() -> C,
    current: Mutex<Option<(String, C)>>,
}

impl<C: Clone> SharedHttpClient<C> {
    pub(crate) const fn new(build: fn() -> C) -> Self {
        Self {
            build,
            current: Mutex::new(None),
        }
    }

    pub(crate) fn get(&self) -> C {
        let proxy = format!("{:?}", Matcher::from_system());
        {
            let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((key, client)) = current.as_ref() {
                if *key == proxy {
                    return client.clone();
                }
            }
        }
        // 在锁外构建新客户端，避免 TLS/代理初始化阻塞其他并发调用方。
        let client = (self.build)();
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        *current = Some((proxy, client.clone()));
        client
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static BUILDS: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn reuses_client_until_system_proxy_changes() {
        let shared = SharedHttpClient::new(|| BUILDS.fetch_add(1, Ordering::SeqCst));
        assert_eq!(shared.get(), shared.get());
        // 只改绕过列表，不影响其他用例实际走的代理。
        let previous = std::env::var_os("NO_PROXY");
        std::env::set_var("NO_PROXY", "sayit-shared-http-test.invalid");
        let changed = shared.get();
        match previous {
            Some(value) => std::env::set_var("NO_PROXY", value),
            None => std::env::remove_var("NO_PROXY"),
        }
        assert_eq!(BUILDS.load(Ordering::SeqCst), 2);
        assert_eq!(changed, 1);
    }

    #[test]
    fn error_chain_expands_nested_sources_and_deduplicates() {
        #[derive(Debug)]
        struct NestedError {
            message: &'static str,
            inner: Option<Box<NestedError>>,
        }
        impl std::fmt::Display for NestedError {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.message)
            }
        }
        impl std::error::Error for NestedError {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                self.inner
                    .as_deref()
                    .map(|inner| inner as &(dyn std::error::Error + 'static))
            }
        }

        let err = NestedError {
            message: "error sending request",
            inner: Some(Box::new(NestedError {
                message: "error sending request",
                inner: Some(Box::new(NestedError {
                    message: "tcp connect error: connection refused",
                    inner: None,
                })),
            })),
        };
        assert_eq!(
            format_error_chain(&err),
            "error sending request: tcp connect error: connection refused"
        );
    }

    #[test]
    fn sanitize_proxy_uri_strips_credentials_and_path() {
        let uri: http::Uri = "http://user:secret@127.0.0.1:17890/path?token=abc"
            .parse()
            .unwrap();
        assert_eq!(sanitize_proxy_uri(&uri), "http://127.0.0.1:17890");
    }

    #[tokio::test]
    async fn proxy_connect_failure_falls_back_to_direct_client() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // 申请一个端口后立刻释放，保证连接到该“代理端口”必然触发 ConnectionRefused。
        let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dead_proxy_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);

        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = target_listener.accept().await.unwrap();
            let mut buf = [0_u8; 512];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        });

        let proxy_url = format!("http://127.0.0.1:{dead_proxy_port}");
        let proxied_client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(&proxy_url).unwrap())
            .connect_timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap();
        let direct_client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap();

        let target_url = format!("http://127.0.0.1:{target_port}/catalog.json");
        let resp = send_get_with_proxy_resolver(
            &proxied_client,
            || Ok(direct_client.clone()),
            &target_url,
            None,
            |_| Some(proxy_url.clone()),
        )
        .await
        .expect("should succeed via direct fallback");
        assert_eq!(resp.text().await.unwrap(), "ok");
        server.await.unwrap();

        // 若直连目标同样拒绝连接，报错应同时带出脱敏代理地址与直连失败原因。
        let err = send_get_with_proxy_resolver(
            &proxied_client,
            || Ok(direct_client),
            &format!("http://127.0.0.1:{dead_proxy_port}/catalog.json"),
            None,
            |_| Some(proxy_url.clone()),
        )
        .await
        .unwrap_err();
        let message = err.format_chain();
        assert!(message.contains(&proxy_url), "{message}");
        assert!(message.contains("已尝试直连仍失败"), "{message}");
    }
}
