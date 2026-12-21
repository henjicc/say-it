//! xdg-desktop-portal 通用请求/会话辅助：
//! - 抑制/全局快捷键与远程控制共用的 Request 响应等待；
//! - 通过 handle_token 预知请求对象路径，先订阅 Response 再调用方法，避免竞态；
//! - 不依赖桌面环境私有接口。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{DynamicType, OwnedValue, Str, Value};

pub(crate) const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
/// 与 Linux 安装包生成的 `say-it.desktop` 文件名一致；xdg-desktop-portal 1.20+ 要求宿主应用先登记。
pub(crate) const HOST_APP_ID: &str = "say-it";
pub(crate) const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
pub(crate) const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";
pub(crate) const SESSION_INTERFACE: &str = "org.freedesktop.portal.Session";

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_token(prefix: &str) -> String {
    format!(
        "sayit_{prefix}_{}_{}",
        std::process::id(),
        TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

pub(crate) fn portal_request_path(conn: &Connection, token: &str) -> String {
    let sender = conn
        .unique_name()
        .map(|name| name.to_string())
        .unwrap_or_default();
    let sender = sender.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
}

pub(crate) fn owned_str(value: impl Into<String>) -> OwnedValue {
    OwnedValue::from(Str::from(value.into()))
}

pub(crate) fn value_str(value: &OwnedValue) -> Option<String> {
    let mut current: &Value<'_> = value;
    loop {
        match current {
            Value::Value(inner) => current = inner,
            Value::Str(text) => return Some(text.to_string()),
            Value::ObjectPath(path) => return Some(path.to_string()),
            _ => return None,
        }
    }
}

pub(crate) fn value_u32(value: &OwnedValue) -> Option<u32> {
    let mut current: &Value<'_> = value;
    loop {
        match current {
            Value::Value(inner) => current = inner,
            Value::U32(number) => return Some(*number),
            _ => return None,
        }
    }
}

pub(crate) fn register_host_app(conn: &Connection) -> Result<(), String> {
    let options: HashMap<String, OwnedValue> = HashMap::new();
    conn.call_method(
        Some(PORTAL_DEST),
        PORTAL_PATH,
        Some("org.freedesktop.host.portal.Registry"),
        "Register",
        &zbus::zvariant::DynamicTuple((HOST_APP_ID, options)),
    )
    .map_err(|error| format!("向 xdg-desktop-portal 登记应用 ID 失败：{error}"))?;
    Ok(())
}

pub(crate) fn interface_available(interface: &str) -> bool {
    let Ok(conn) = Connection::session() else {
        return false;
    };
    conn.call_method(
        Some(PORTAL_DEST),
        PORTAL_PATH,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(interface, "version"),
    )
    .is_ok()
}

/// 调用返回 Request 句柄的 portal 方法，并等待 `org.freedesktop.portal.Request.Response`。
/// `path` 为预先订阅的请求对象路径（由 `portal_request_path` 推出）。
pub(crate) fn call_request<B>(
    conn: &Connection,
    interface: &str,
    method: &str,
    path: &str,
    body: &B,
) -> Result<HashMap<String, OwnedValue>, String>
where
    B: serde::Serialize + DynamicType,
{
    let proxy = Proxy::new(conn, PORTAL_DEST, path, REQUEST_INTERFACE)
        .map_err(|error| format!("创建 portal 请求代理失败：{error}"))?;
    let mut signals = proxy
        .receive_signal("Response")
        .map_err(|error| format!("订阅 portal Response 失败：{error}"))?;
    conn.call_method(
        Some(PORTAL_DEST),
        PORTAL_PATH,
        Some(interface),
        method,
        body,
    )
    .map_err(|error| format!("调用 {interface}.{method} 失败：{error}"))?;
    let message = signals
        .next()
        .ok_or_else(|| format!("{interface}.{method} 未返回 Response"))?;
    let (response, results): (u32, HashMap<String, OwnedValue>) = message
        .body()
        .deserialize()
        .map_err(|error| format!("解析 portal Response 失败：{error}"))?;
    if response != 0 {
        return Err(format!("portal 请求被取消或拒绝（response={response}）"));
    }
    Ok(results)
}

/// 创建 portal 会话，返回返回结果里的 session_handle 和 session 对象路径。
pub(crate) fn create_session(
    conn: &Connection,
    interface: &str,
    prefix: &str,
) -> Result<String, String> {
    let handle_token = next_token(&format!("{prefix}_handle"));
    let session_token = next_token(&format!("{prefix}_session"));
    let path = portal_request_path(conn, &handle_token);
    let mut options: HashMap<String, OwnedValue> = HashMap::new();
    options.insert("handle_token".into(), owned_str(handle_token));
    options.insert("session_handle_token".into(), owned_str(session_token));
    let results = call_request(conn, interface, "CreateSession", &path, &(options,))?;
    results
        .get("session_handle")
        .and_then(value_str)
        .ok_or_else(|| "portal 会话结果缺少 session_handle".to_string())
}


