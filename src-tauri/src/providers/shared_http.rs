use std::sync::Mutex;

use hyper_util::client::proxy::matcher::Matcher;
use serde_json::{json, Value};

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
}
