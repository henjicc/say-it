use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use crate::cancellation::CancellationFlag;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{accept, Message};

use super::{HostRuntimeRecorder, SdkHostBindings};
use crate::providers::credential_store::{CredentialKey, CredentialStore, CredentialStoreHandle};
use crate::providers::plugin::PluginRuntimeSpec;
use crate::providers::plugin_runtime::JsProviderRuntime;
use crate::providers::ProviderProfile;

const SECRET: &str = "sk-sayit-test-secret";

#[path = "upload_tests.rs"]
mod upload_tests;

fn fixture(source: &str) -> (PathBuf, PluginRuntimeSpec, ProviderProfile) {
    let root = std::env::temp_dir().join(format!("sayit-sdk-runtime-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("connector")).unwrap();
    std::fs::write(root.join("connector/index.js"), source).unwrap();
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
        id: "bailian".into(),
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

#[derive(Clone)]
struct TestCredentials;

impl CredentialStore for TestCredentials {
    fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
        assert_eq!(key, &CredentialKey::provider("bailian", "apiKey").unwrap());
        Ok(Some(SECRET.into()))
    }

    fn set(&self, _key: &CredentialKey, _value: &str) -> Result<(), String> {
        panic!("test runtime must not write credentials")
    }

    fn delete(&self, _key: &CredentialKey) -> Result<(), String> {
        panic!("test runtime must not delete credentials")
    }
}

#[derive(Clone)]
struct BlockingCredentials;

impl CredentialStore for BlockingCredentials {
    fn get(&self, _key: &CredentialKey) -> Result<Option<String>, String> {
        thread::sleep(Duration::from_millis(250));
        Ok(Some(SECRET.into()))
    }

    fn set(&self, _key: &CredentialKey, _value: &str) -> Result<(), String> {
        unreachable!("blocking fixture never writes credentials")
    }

    fn delete(&self, _key: &CredentialKey) -> Result<(), String> {
        unreachable!("blocking fixture never deletes credentials")
    }
}

#[derive(Clone)]
struct TestRecorder(Arc<Mutex<Vec<Value>>>);

impl HostRuntimeRecorder for TestRecorder {
    fn record(&self, event: Value) {
        self.0.lock().unwrap().push(event);
    }
}

fn bindings(records: Arc<Mutex<Vec<Value>>>) -> SdkHostBindings {
    SdkHostBindings {
        owner_id: "builtin:bailian".into(),
        provider_id: "bailian".into(),
        request_id: "request-1".into(),
        credential_scopes: HashSet::from(["api-key".into()]),
        credential_key: CredentialKey::provider("bailian", "apiKey").unwrap(),
        credentials: CredentialStoreHandle::from_store(Arc::new(TestCredentials)),
        recorder: Arc::new(TestRecorder(records)),
    }
}

fn spawn_chunked_http(chunks: Vec<Vec<u8>>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 4096];
        let _ = stream.read(&mut request);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        for chunk in chunks {
            write!(stream, "{:X}\r\n", chunk.len()).unwrap();
            stream.write_all(&chunk).unwrap();
            stream.write_all(b"\r\n").unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(20));
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
    });
    (format!("http://{address}/events"), handle)
}

fn spawn_stalled_http() -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 4096];
        let _ = stream.read(&mut request);
        thread::sleep(Duration::from_millis(250));
    });
    (format!("http://{address}/stalled"), handle)
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4096];
    let mut expected_bytes = None;
    loop {
        let count = stream.read(&mut chunk).unwrap();
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
        if expected_bytes.is_none() {
            if let Some(header_end) = request.windows(4).position(|value| value == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or_default();
                expected_bytes = Some(header_end + 4 + content_length);
            }
        }
        if expected_bytes.is_some_and(|expected| request.len() >= expected) {
            break;
        }
    }
    request
}

fn spawn_redirect_http(
    status: u16,
) -> (
    String,
    Receiver<Vec<u8>>,
    thread::JoinHandle<()>,
    thread::JoinHandle<()>,
) {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_address = target.local_addr().unwrap();
    let redirect = TcpListener::bind("127.0.0.1:0").unwrap();
    let redirect_address = redirect.local_addr().unwrap();
    let (captured_tx, captured_rx) = mpsc::sync_channel(1);
    let target_handle = thread::spawn(move || {
        let (mut stream, _) = target.accept().unwrap();
        captured_tx.send(read_http_request(&mut stream)).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
    });
    let redirect_handle = thread::spawn(move || {
        let (mut stream, _) = redirect.accept().unwrap();
        let _ = read_http_request(&mut stream);
        write!(
            stream,
            "HTTP/1.1 {status} Redirect\r\nLocation: http://{target_address}/target\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    });
    (
        format!("http://{redirect_address}/start"),
        captured_rx,
        redirect_handle,
        target_handle,
    )
}

fn spawn_captured_http() -> (String, Receiver<Vec<u8>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (captured_tx, captured_rx) = mpsc::sync_channel(1);
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        captured_tx.send(read_http_request(&mut stream)).unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
    });
    (format!("http://{address}/upload"), captured_rx, handle)
}

fn create_sdk_runtime(
    source: &str,
    mut spec: PluginRuntimeSpec,
    profile: &ProviderProfile,
    cancelled: Arc<CancellationFlag>,
    inputs: HashMap<String, PathBuf>,
    records: Arc<Mutex<Vec<Value>>>,
) -> JsProviderRuntime {
    spec.permissions.push("localNetwork".into());
    JsProviderRuntime::create_with_sdk_bindings(
        spec,
        profile,
        Duration::from_secs(5),
        cancelled,
        inputs,
        bindings(records),
    )
    .unwrap_or_else(|error| panic!("SDK QuickJS fixture 创建失败 ({source}): {error}"))
}

#[test]
fn quickjs_multipart_uses_native_request_body_without_json_array_oom() {
    let source = r#"
export default () => ({
  async invoke(request) {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const media = await runtime.media.read('media-1');
    const uploadBytes = new Uint8Array(media.bytes.byteLength);
    uploadBytes.set(media.bytes);
    const form = new FormData();
    form.append('model', 'whisper-large-v3-turbo');
    form.append('file', new Blob([uploadBytes], { type: media.mimeType }), media.filename);
    const response = await runtime.transport.fetch(request.payload.url, {
      method: 'POST',
      body: form,
    });
    return {
      status: response.status,
      text: await response.text(),
      byteLength: media.bytes.byteLength,
    };
  }
});
"#;
    let (url, captured, server) = spawn_captured_http();
    let (root, spec, profile) = fixture(source);
    let media = root.join("sample.wav");
    let media_bytes = 10 * 1024 * 1024;
    std::fs::File::create(&media)
        .unwrap()
        .set_len(media_bytes as u64)
        .unwrap();
    let runtime = create_sdk_runtime(
        source,
        spec,
        &profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::from([("media-1".into(), media)]),
        Arc::new(Mutex::new(Vec::new())),
    );

    let result = runtime
        .call(
            "invoke",
            &json!({"payload":{"url":url}}),
            Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(result["status"], 200);
    assert_eq!(result["text"], "ok");
    assert_eq!(result["byteLength"], media_bytes);

    let request = captured.recv().unwrap();
    let header_end = request
        .windows(4)
        .position(|value| value == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
    assert!(headers.contains("content-type: multipart/form-data; boundary="));
    assert!(request.len() > media_bytes);
    assert!(request
        .windows(b"filename=\"sample.wav\"".len())
        .any(|value| value == b"filename=\"sample.wav\""));
    assert!(request
        .windows(b"whisper-large-v3-turbo".len())
        .any(|value| value == b"whisper-large-v3-turbo"));
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bounds_blocking_credential_store_by_host_deadline() {
    let source = r#"
export default () => ({
  async invoke() {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    await runtime.credentials.get('api-key', 'bailian');
    return { unexpected: true };
  }
});
"#;
    let (root, spec, profile) = fixture(source);
    let records = Arc::new(Mutex::new(Vec::new()));
    let bindings = SdkHostBindings {
        owner_id: "builtin:bailian".into(),
        provider_id: "bailian".into(),
        request_id: "blocked-credential".into(),
        credential_scopes: HashSet::from(["api-key".into()]),
        credential_key: CredentialKey::provider("bailian", "apiKey").unwrap(),
        credentials: CredentialStoreHandle::from_store(Arc::new(BlockingCredentials)),
        recorder: Arc::new(TestRecorder(records)),
    };
    let runtime = JsProviderRuntime::create_with_sdk_bindings(
        spec,
        &profile,
        Duration::from_secs(1),
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        bindings,
    )
    .unwrap();
    let started = std::time::Instant::now();
    let error = runtime
        .call("invoke", &json!({}), Duration::from_millis(50))
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(
        error.contains("SDK_RUNTIME_TIMEOUT") || error.contains("插件操作超时"),
        "{error}"
    );
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cancellation_interrupts_blocking_credential_wait() {
    let (root, spec, profile) = fixture("export default () => ({ async invoke() { await globalThis.__sayitCreateRuntimeContext().credentials.get('api-key', 'bailian'); return { unexpected: true }; } });");
    let mut bindings = bindings(Arc::new(Mutex::new(Vec::new())));
    bindings.credentials = CredentialStoreHandle::from_store(Arc::new(BlockingCredentials));
    let flag = Arc::new(CancellationFlag::default());
    let runtime = JsProviderRuntime::create_with_sdk_bindings(
        spec,
        &profile,
        Duration::from_secs(1),
        flag.clone(),
        HashMap::new(),
        bindings,
    )
    .unwrap();
    let cancel = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        flag.store(true, std::sync::atomic::Ordering::Release);
    });
    let started = std::time::Instant::now();
    let error = runtime
        .call("invoke", &json!({}), Duration::from_secs(1))
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(200));
    assert!(
        error.contains("SDK_RUNTIME_CANCELLED") || error.contains("取消"),
        "{error}"
    );
    cancel.join().unwrap();
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    drop(runtime);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn streams_sse_and_decodes_utf8_split_across_chunks() {
    let source = r#"
export default () => ({
  async invoke(request) {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const response = await runtime.transport.fetch(request.payload.url);
    const reader = response.body.getReader();
    const decoder = new TextDecoder('utf-8');
    let text = '';
    while (true) {
      const chunk = await reader.read();
      if (chunk.done) break;
      text += decoder.decode(chunk.value, { stream: true });
    }
    text += decoder.decode();
    reader.releaseLock();
    const event = JSON.parse(text.split('\n\n')[0].slice(6));
    let clearedTimerFired = false;
    const clearedTimer = setTimeout(() => { clearedTimerFired = true; }, 1);
    clearTimeout(clearedTimer);
    await new Promise(resolve => setTimeout(resolve, 5));
    return {
      event,
      text,
      status: response.status,
      contentType: response.headers.get('content-type'),
      globalFetch: typeof globalThis.fetch,
      clearedTimerFired,
    };
  }
});
"#;
    let payload = "data: {\"text\":\"测试\"}\n\n".as_bytes().to_vec();
    let split = "data: {\"text\":\"".as_bytes().len() + 1;
    let chunks = vec![payload[..split].to_vec(), payload[split..].to_vec()];
    let (url, server) = spawn_chunked_http(chunks);
    let (root, spec, profile) = fixture(source);
    let records = Arc::new(Mutex::new(Vec::new()));
    let runtime = create_sdk_runtime(
        source,
        spec,
        &profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        records,
    );
    let result = runtime
        .call(
            "invoke",
            &json!({"payload":{"url":url}}),
            Duration::from_secs(3),
        )
        .unwrap();
    assert_eq!(result["event"]["text"], "测试");
    assert_eq!(result["status"], 200);
    assert_eq!(result["contentType"], "text/event-stream");
    assert_eq!(result["globalFetch"], "undefined");
    assert_eq!(result["clearedTimerFired"], false);
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn quickjs_fetch_applies_redirect_method_body_and_cross_origin_header_rules() {
    let source = r#"
export default () => ({
  async invoke(request) {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const results = [];
    for (const url of request.payload.urls) {
      const response = await runtime.transport.fetch(url, {
        method: 'POST',
        headers: {
          Authorization: 'Bearer redirect-secret',
          Cookie: 'session=redirect-secret',
          'Proxy-Authorization': 'Basic redirect-secret',
          'Content-Type': 'text/plain',
          'X-Request-Id': 'request-1',
        },
        body: 'payload',
      });
      results.push({ status: response.status, text: await response.text() });
    }
    return results;
  }
});
"#;
    let (found_url, found_request, found_redirect, found_target) = spawn_redirect_http(302);
    let (temporary_url, temporary_request, temporary_redirect, temporary_target) =
        spawn_redirect_http(307);
    let (root, spec, profile) = fixture(source);
    let runtime = create_sdk_runtime(
        source,
        spec,
        &profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        Arc::new(Mutex::new(Vec::new())),
    );
    let result = runtime
        .call(
            "invoke",
            &json!({"payload":{"urls":[found_url, temporary_url]}}),
            Duration::from_secs(3),
        )
        .unwrap();
    assert_eq!(
        result,
        json!([{"status":200,"text":"ok"},{"status":200,"text":"ok"}])
    );

    let found = String::from_utf8(found_request.recv().unwrap()).unwrap();
    let found_lower = found.to_ascii_lowercase();
    assert!(found.starts_with("GET /target HTTP/1.1\r\n"), "{found}");
    assert!(!found_lower.contains("authorization:"), "{found}");
    assert!(!found_lower.contains("cookie:"), "{found}");
    assert!(!found_lower.contains("content-type:"), "{found}");
    assert!(!found.ends_with("payload"), "{found}");
    assert!(found_lower.contains("x-request-id: request-1"), "{found}");

    let temporary = String::from_utf8(temporary_request.recv().unwrap()).unwrap();
    let temporary_lower = temporary.to_ascii_lowercase();
    assert!(
        temporary.starts_with("POST /target HTTP/1.1\r\n"),
        "{temporary}"
    );
    assert!(!temporary_lower.contains("authorization:"), "{temporary}");
    assert!(!temporary_lower.contains("cookie:"), "{temporary}");
    assert!(
        temporary_lower.contains("content-type: text/plain"),
        "{temporary}"
    );
    assert!(temporary.ends_with("payload"), "{temporary}");

    found_redirect.join().unwrap();
    found_target.join().unwrap();
    temporary_redirect.join().unwrap();
    temporary_target.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn injects_scoped_credentials_media_logging_and_trace_without_leaks() {
    let source = r#"
export default () => ({
  async invoke() {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const secret = await runtime.credentials.get('api-key', 'bailian');
    const media = await runtime.media.read('media-1');
    let providerDenied = false;
    let scopeDenied = false;
    let pathDenied = false;
    let networkDenied = false;
    let networkError = '';
    let abortDenied = false;
    let oversizedError = '';
    try { await runtime.credentials.get('api-key', 'groq'); } catch (_) { providerDenied = true; }
    try { await runtime.credentials.get('other', 'bailian'); } catch (_) { scopeDenied = true; }
    try { await runtime.media.read('/etc/passwd'); } catch (_) { pathDenied = true; }
    try { await runtime.media.read('media-oversized'); } catch (error) { oversizedError = String(error.message || error); }
    const form = new FormData();
    form.append('purpose', 'asr');
    form.append('file', new Blob([media.bytes], { type: media.mimeType }), media.filename);
    try {
      await runtime.transport.fetch('http://127.0.0.1:1/upload', { method: 'POST', body: form });
    } catch (error) {
      networkDenied = true;
      networkError = String(error.message || error);
    }
    const controller = new AbortController();
    controller.abort();
    try { await runtime.transport.fetch('http://127.0.0.1:1/', { signal: controller.signal }); } catch (_) { abortDenied = true; }
    runtime.logger.info(`authorization=${secret}`, { event: 'sdk.request', token: secret, bytes: media.bytes.length });
    runtime.logger.warn(secret, { event: 'sdk.retry' });
    runtime.logger.info('稳定日志消息', { event: 'sdk.complete', bytes: media.bytes.length });
    const span = runtime.tracer.startSpan('sdk.asr', { modelId: 'paraformer-realtime-v2', authorization: secret });
    span.end(new Error(secret));
    return {
      text: new TextDecoder().decode(media.bytes),
      mimeType: media.mimeType,
      filename: media.filename,
      byteLength: media.bytes.byteLength,
      oversizedError,
      secretLength: secret.length,
      providerDenied,
      scopeDenied,
      pathDenied,
      networkDenied,
      networkError,
      abortDenied,
      nodeGlobals: [typeof globalThis.process, typeof globalThis.require],
      webGlobals: [typeof globalThis.URL, typeof globalThis.Blob, typeof globalThis.FormData],
      parsedUrl: [new URL('https://example.com/path?q=1').protocol, new URL('https://example.com/path?q=1').pathname],
    };
  }
});
"#;
    let (root, mut spec, profile) = fixture(source);
    let media = root.join("sample.wav");
    let media_text = "媒体内容".repeat(20_000);
    std::fs::write(&media, &media_text).unwrap();
    let oversized = root.join("oversized.wav");
    let oversized_file = std::fs::File::create(&oversized).unwrap();
    oversized_file.set_len(10 * 1024 * 1024 + 1).unwrap();
    // 本测试刻意移除网络权限，证明 SDK adapter 不能绕过 manifest capability。
    spec.permissions.clear();
    let records = Arc::new(Mutex::new(Vec::new()));
    let runtime = JsProviderRuntime::create_with_sdk_bindings(
        spec,
        &profile,
        Duration::from_secs(5),
        Arc::new(CancellationFlag::new(false)),
        HashMap::from([
            ("media-1".into(), media),
            ("media-oversized".into(), oversized),
        ]),
        bindings(records.clone()),
    )
    .unwrap();
    let result = runtime
        .call("invoke", &json!({}), Duration::from_secs(3))
        .unwrap();
    assert_eq!(result["text"], media_text);
    assert_eq!(result["byteLength"], media_text.len());
    assert!(result["oversizedError"]
        .as_str()
        .unwrap()
        .contains("10 MiB"));
    assert_eq!(result["mimeType"], "audio/wav");
    assert_eq!(result["filename"], "sample.wav");
    assert_eq!(result["secretLength"], SECRET.len());
    for key in [
        "providerDenied",
        "scopeDenied",
        "pathDenied",
        "networkDenied",
        "abortDenied",
    ] {
        assert_eq!(result[key], true, "{key} 应被宿主拒绝");
    }
    assert_eq!(result["nodeGlobals"], json!(["undefined", "undefined"]));
    assert_eq!(
        result["webGlobals"],
        json!(["function", "function", "function"])
    );
    assert_eq!(result["parsedUrl"], json!(["https:", "/path"]));
    assert!(result["networkError"]
        .as_str()
        .unwrap()
        .contains("未声明 network"));
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    let records = records.lock().unwrap();
    let log_messages = records
        .iter()
        .filter(|event| event["type"] == "log")
        .map(|event| event["message"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        log_messages,
        [
            "[日志包含敏感字段，已脱敏]",
            "[日志包含敏感字段，已脱敏]",
            "稳定日志消息"
        ]
    );
    let serialized = serde_json::to_string(&*records).unwrap();
    assert!(!serialized.contains(SECRET));
    assert!(!serialized.contains("authorization"));
    assert!(serialized.contains("sdk.request"));
    assert!(serialized.contains("paraformer-realtime-v2"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn quickjs_initialize_receives_non_secret_config_only() {
    let source = r#"
export default () => {
  let initializedConfig = null;
  return {
    async initialize(request) { initializedConfig = request.config; },
    async invoke() { return initializedConfig; }
  };
};
"#;
    let (root, spec, mut profile) = fixture(source);
    profile.auth_kind = "api-key".into();
    profile.config = json!({"apiKey": SECRET, "region": "cn-beijing"});
    let runtime = create_sdk_runtime(
        source,
        spec,
        &profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        Arc::new(Mutex::new(Vec::new())),
    );

    let result = runtime
        .call("invoke", &json!({}), Duration::from_secs(3))
        .unwrap();

    assert_eq!(result["region"], "cn-beijing");
    assert!(result.get("apiKey").is_none());
    assert!(!serde_json::to_string(&result).unwrap().contains(SECRET));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn propagates_websocket_text_binary_close_and_releases_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = accept(stream).unwrap();
        assert_eq!(socket.read().unwrap().into_text().unwrap(), "hello");
        socket.send(Message::Text("world".into())).unwrap();
        assert_eq!(socket.read().unwrap().into_data(), vec![1, 2, 3]);
        socket.send(Message::Binary(vec![4, 5, 6].into())).unwrap();
        let _ = socket.close(None);
    });
    let source = r#"
export default () => ({
  async invoke(request) {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const connection = await runtime.realtime.connect(request.payload.url, { headers: { 'x-test': 'yes' } });
    const iterator = connection.messages[Symbol.asyncIterator]();
    await connection.send('hello');
    const text = (await iterator.next()).value.data;
    await connection.send(new Uint8Array([1, 2, 3]));
    const binary = (await iterator.next()).value.data;
    await connection.close(1000, 'done');
    return { text, binary: Array.from(binary) };
  }
});
"#;
    let (root, spec, profile) = fixture(source);
    let records = Arc::new(Mutex::new(Vec::new()));
    let runtime = create_sdk_runtime(
        source,
        spec,
        &profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        records,
    );
    let result = runtime
        .call(
            "invoke",
            &json!({"payload":{"url":format!("ws://{address}/realtime")}}),
            Duration::from_secs(3),
        )
        .unwrap();
    assert_eq!(result["text"], "world");
    assert_eq!(result["binary"], json!([4, 5, 6]));
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    server.join().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn stops_blocked_http_on_cancel_and_timeout_without_leaking_streams() {
    let source = r#"
export default () => ({
  async invoke(request) {
    const runtime = globalThis.__sayitCreateRuntimeContext();
    const timer = setTimeout(() => {}, 10_000);
    try {
      await runtime.transport.fetch(request.payload.url);
      return { unexpected: true };
    } finally {
      clearTimeout(timer);
    }
  }
});
"#;

    let (cancel_url, cancel_server) = spawn_stalled_http();
    let (cancel_root, cancel_spec, cancel_profile) = fixture(source);
    let (asr_handle, mut asr_input) = crate::state::AsrStreamHandle::channel();
    for _ in 0..1000 {
        asr_handle
            .tx
            .send(crate::state::AsrStreamInput::RawF32(vec![0.1; 4096]))
            .unwrap();
    }
    let cancelled = asr_input.cancellation_flag();
    let runtime = create_sdk_runtime(
        source,
        cancel_spec,
        &cancel_profile,
        cancelled.clone(),
        HashMap::new(),
        Arc::new(Mutex::new(Vec::new())),
    );
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(40));
        asr_handle.stop();
    });
    let error = runtime
        .call(
            "invoke",
            &json!({"payload":{"url":cancel_url}}),
            Duration::from_secs(2),
        )
        .unwrap_err();
    assert!(error.contains("取消") || error.contains("CANCELLED") || error.contains("interrupted"));
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    trigger.join().unwrap();
    assert!(matches!(
        asr_input.try_recv(),
        Ok(crate::state::AsrStreamInput::Stop)
    ));
    cancel_server.join().unwrap();
    std::fs::remove_dir_all(cancel_root).unwrap();

    let (timeout_url, timeout_server) = spawn_stalled_http();
    let (timeout_root, timeout_spec, timeout_profile) = fixture(source);
    let runtime = create_sdk_runtime(
        source,
        timeout_spec,
        &timeout_profile,
        Arc::new(CancellationFlag::new(false)),
        HashMap::new(),
        Arc::new(Mutex::new(Vec::new())),
    );
    let error = runtime
        .call(
            "invoke",
            &json!({"payload":{"url":timeout_url}}),
            Duration::from_millis(40),
        )
        .unwrap_err();
    assert!(error.contains("超时") || error.contains("TIMEOUT") || error.contains("interrupted"));
    assert_eq!(runtime.sdk_resource_counts(), (0, 0, 0));
    timeout_server.join().unwrap();
    std::fs::remove_dir_all(timeout_root).unwrap();
}
