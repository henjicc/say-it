//! 官方模型包与插件目录：从 ModelScope 仓库读取 `catalog.json`（本地模型）与 `plugins.json`（官方 JS 插件），
//! 一键安装经官方公钥签名的包并支持检查更新。新增官方包只需更新仓库目录，不用发版。
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(not(sayit_sdk_host))]
use tauri::Emitter;

#[cfg(not(sayit_sdk_host))]
use crate::application::plugin_management::{
    download_model_pack_files, install_provider_plugin, list_provider_plugins,
};
use crate::providers::model_download;
use crate::providers::shared_http::{format_error_chain, reqwest_error_diagnostics};
#[cfg(not(sayit_sdk_host))]
use crate::providers::plugin::{plugin_staging_dir, PluginRegistrySnapshot};
use crate::providers::plugin::safe_model_file_path;
#[cfg(not(sayit_sdk_host))]
use crate::state::RuntimeState;

#[cfg(not(sayit_sdk_host))]
pub(crate) const OFFICIAL_MODEL_CATALOG_UPDATED_EVENT: &str = "official-model-catalog-updated";
#[cfg(not(sayit_sdk_host))]
pub(crate) const OFFICIAL_PLUGIN_CATALOG_UPDATED_EVENT: &str = "official-plugin-catalog-updated";

const REPO_BASE: &str = "https://modelscope.cn/models/henjicc/sayit-models/resolve/master";
const CATALOG_FORMAT_VERSION: u32 = 1;
const MAX_CATALOG_BYTES: usize = 256 * 1024;
const MAX_MANIFEST_PACK_BYTES: u64 = 1024 * 1024;
const MAX_OFFICIAL_PLUGIN_BYTES: u64 = 4 * 1024 * 1024;

/// 本次运行最近一次读到的官方目录。主窗口关掉会销毁页面，重开时先拿它显示，再联网刷新。
#[cfg(not(sayit_sdk_host))]
static LAST_CATALOG: std::sync::Mutex<Option<Vec<OfficialModelPack>>> = std::sync::Mutex::new(None);
#[cfg(not(sayit_sdk_host))]
static LAST_PLUGIN_CATALOG: std::sync::Mutex<Option<Vec<OfficialProviderPlugin>>> =
    std::sync::Mutex::new(None);
/// 串行化官方 JS 插件的安装与注册表重载，避免多插件同时更新时目录替换与全量扫描交错。
#[cfg(not(sayit_sdk_host))]
static PLUGIN_INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    format_version: u32,
    packs: Vec<OfficialModelPack>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PluginCatalog {
    format_version: u32,
    plugins: Vec<OfficialProviderPlugin>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialModelPack {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    manifest: CatalogFile,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialProviderPlugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    package: CatalogFile,
}

/// 目录只给仓库内的相对路径，下载地址由宿主拼出，目录无法把安装引到别的站点。
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogFile {
    path: String,
    sha256: String,
    size_bytes: u64,
}

async fn read_bounded_response(
    response: reqwest::Response,
    max_bytes: usize,
    label: &str,
    target: &str,
) -> Result<Vec<u8>, String> {
    use futures_util::StreamExt;
    if let Some(len) = response.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("{label}过大"));
        }
    }
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            crate::application::diagnostics::event(
                "warn",
                "officialCatalog.requestFailed",
                serde_json::json!({
                    "target": target,
                    "stage": "stream",
                    "cause": reqwest_error_diagnostics(&error),
                }),
            );
            format!("读取{label}失败：{}", format_error_chain(&error))
        })?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label}过大"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn validate_catalog_file(
    file: &CatalogFile,
    item_id: &str,
    max_bytes: u64,
    catalog_label: &str,
    item_label: &str,
) -> Result<(), String> {
    // 只允许普通文件名字符，百分号编码的 `..` 也就无法跳出本仓库。
    if !file
        .path
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
    {
        return Err(format!("{catalog_label}路径非法：{}", file.path));
    }
    safe_model_file_path(&file.path)?;
    if file.size_bytes == 0 || file.size_bytes > max_bytes {
        return Err(format!("{item_label}体积超出允许范围：{item_id}"));
    }
    Ok(())
}

fn parse_plugin_catalog_bytes(bytes: &[u8]) -> Result<Vec<OfficialProviderPlugin>, String> {
    let catalog: PluginCatalog =
        serde_json::from_slice(bytes).map_err(|error| format!("官方插件目录格式错误：{error}"))?;
    if catalog.format_version != CATALOG_FORMAT_VERSION {
        return Err("官方插件目录格式已更新，请升级软件".into());
    }
    for plugin in &catalog.plugins {
        validate_catalog_file(
            &plugin.package,
            &plugin.id,
            MAX_OFFICIAL_PLUGIN_BYTES,
            "官方插件目录",
            "官方插件包",
        )?;
    }
    Ok(catalog.plugins)
}

async fn send_official_get(
    client: &reqwest::Client,
    target: &str,
    error_prefix: &str,
) -> Result<reqwest::Response, String> {
    let url = format!("{REPO_BASE}/{target}");
    let response = model_download::send_https_get(client, &url, None)
        .await
        .map_err(|error| {
            crate::application::diagnostics::event(
                "warn",
                "officialCatalog.requestFailed",
                serde_json::json!({
                    "target": target,
                    "stage": "send",
                    "cause": error.diagnostics(),
                }),
            );
            format!("{error_prefix}：{}", error.format_chain())
        })?;
    response.error_for_status().map_err(|error| {
        crate::application::diagnostics::event(
            "warn",
            "officialCatalog.requestFailed",
            serde_json::json!({
                "target": target,
                "stage": "status",
                "cause": reqwest_error_diagnostics(&error),
            }),
        );
        format!("{error_prefix}：{}", format_error_chain(&error))
    })
}

async fn fetch_catalog(client: &reqwest::Client) -> Result<Vec<OfficialModelPack>, String> {
    let response = send_official_get(client, "catalog.json", "读取官方模型目录失败").await?;
    let bytes = read_bounded_response(response, MAX_CATALOG_BYTES, "官方模型目录", "catalog.json").await?;
    let catalog: Catalog =
        serde_json::from_slice(&bytes).map_err(|error| format!("官方模型目录格式错误：{error}"))?;
    if catalog.format_version != CATALOG_FORMAT_VERSION {
        return Err("官方模型目录格式已更新，请升级软件".into());
    }
    for pack in &catalog.packs {
        validate_catalog_file(
            &pack.manifest,
            &pack.id,
            MAX_MANIFEST_PACK_BYTES,
            "官方模型目录",
            "官方模型包清单",
        )?;
    }
    Ok(catalog.packs)
}

pub async fn fetch_model_catalog(
    client: &reqwest::Client,
) -> Result<Vec<OfficialModelPack>, String> {
    fetch_catalog(client).await
}

pub async fn fetch_plugin_catalog(
    client: &reqwest::Client,
) -> Result<Vec<OfficialProviderPlugin>, String> {
    let response = send_official_get(client, "plugins.json", "读取官方插件目录失败").await?;
    let bytes = read_bounded_response(response, MAX_CATALOG_BYTES, "官方插件目录", "plugins.json").await?;
    parse_plugin_catalog_bytes(&bytes)
}

#[path = "model_version.rs"]
mod version;
pub fn is_newer_model_version(candidate: &str, installed: &str) -> bool {
    version::is_newer_model_version(candidate, installed)
}

#[cfg(not(sayit_sdk_host))]
pub(crate) fn cached_official_catalog() -> Option<Vec<OfficialModelPack>> {
    LAST_CATALOG.lock().ok().and_then(|guard| guard.clone())
}

#[cfg(not(sayit_sdk_host))]
pub(crate) async fn refresh_official_catalog(
    app: &tauri::AppHandle,
) -> Result<Vec<OfficialModelPack>, String> {
    let packs = fetch_catalog(&model_download::https_client()?).await?;
    *LAST_CATALOG.lock().map_err(|_| "官方模型目录缓存锁失败")? = Some(packs.clone());
    let _ = app.emit(OFFICIAL_MODEL_CATALOG_UPDATED_EVENT, &packs);
    crate::desktop::tray_menu::refresh_now(app);
    Ok(packs)
}

#[cfg(not(sayit_sdk_host))]
pub(crate) fn cached_official_plugin_catalog() -> Option<Vec<OfficialProviderPlugin>> {
    LAST_PLUGIN_CATALOG.lock().ok().and_then(|guard| guard.clone())
}

#[cfg(not(sayit_sdk_host))]
pub(crate) async fn refresh_official_plugin_catalog(
    app: &tauri::AppHandle,
) -> Result<Vec<OfficialProviderPlugin>, String> {
    let plugins = fetch_plugin_catalog(&model_download::https_client()?).await?;
    *LAST_PLUGIN_CATALOG
        .lock()
        .map_err(|_| "官方插件目录缓存锁失败")? = Some(plugins.clone());
    let _ = app.emit(OFFICIAL_PLUGIN_CATALOG_UPDATED_EVENT, &plugins);
    crate::desktop::tray_menu::refresh_now(app);
    Ok(plugins)
}

#[cfg_attr(sayit_sdk_host, allow(dead_code))]
fn count_newer_installed_versions<T>(
    installed: Vec<(String, String)>,
    catalog: &[T],
    entry_id: impl Fn(&T) -> &str,
    entry_version: impl Fn(&T) -> &str,
    ignored_versions: &HashMap<String, String>,
) -> usize {
    installed
        .into_iter()
        .filter(|(id, version)| {
            catalog.iter().find(|item| entry_id(item) == id).is_some_and(|item| {
                let candidate = entry_version(item);
                is_newer_model_version(candidate, version)
                    && ignored_versions
                        .get(id)
                        .is_none_or(|ignored| ignored != candidate)
            })
        })
        .count()
}

/// 统计已安装且存在更高目录版本、且未被用户忽略该版本的本地模型数量（不发网络请求）。
#[cfg(not(sayit_sdk_host))]
pub(crate) fn count_available_model_updates(
    state: &RuntimeState,
    ignored_model_versions: &HashMap<String, String>,
) -> usize {
    let Some(catalog) = cached_official_catalog() else {
        return 0;
    };
    let installed = match state.plugin_registry.lock() {
        Ok(registry) => registry.installed_model_pack_versions(),
        Err(_) => return 0,
    };
    count_newer_installed_versions(
        installed,
        &catalog,
        |pack| pack.id.as_str(),
        |pack| pack.version.as_str(),
        ignored_model_versions,
    )
}

/// 统计已安装且存在更高目录版本、且未被用户忽略该版本的官方 JS 插件数量（不发网络请求）。
#[cfg(not(sayit_sdk_host))]
pub(crate) fn count_available_plugin_updates(
    state: &RuntimeState,
    ignored_versions: &HashMap<String, String>,
) -> usize {
    let Some(catalog) = cached_official_plugin_catalog() else {
        return 0;
    };
    let installed = match state.plugin_registry.lock() {
        Ok(registry) => registry.installed_js_plugin_versions(),
        Err(_) => return 0,
    };
    count_newer_installed_versions(
        installed,
        &catalog,
        |plugin| plugin.id.as_str(),
        |plugin| plugin.version.as_str(),
        ignored_versions,
    )
}

#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) async fn list_official_model_packs(
    app: tauri::AppHandle,
) -> Result<Vec<OfficialModelPack>, String> {
    refresh_official_catalog(&app).await
}

/// 本次运行里读到过的官方目录；还没读过时为空。不联网。
#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) fn cached_official_model_packs() -> Result<Option<Vec<OfficialModelPack>>, String> {
    Ok(LAST_CATALOG.lock().map_err(|_| "官方模型目录缓存锁失败")?.clone())
}

#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) async fn list_official_provider_plugins(
    app: tauri::AppHandle,
) -> Result<Vec<OfficialProviderPlugin>, String> {
    refresh_official_plugin_catalog(&app).await
}

/// 本次运行里读到过的官方插件目录；还没读过时为空。不联网。
#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) fn cached_official_provider_plugins(
) -> Result<Option<Vec<OfficialProviderPlugin>>, String> {
    Ok(LAST_PLUGIN_CATALOG
        .lock()
        .map_err(|_| "官方插件目录缓存锁失败")?
        .clone())
}

pub async fn download_official_plugin(plugin_id: &str) -> Result<(OfficialProviderPlugin, Vec<u8>), String> {
    let client = model_download::https_client()?;
    let catalog = fetch_plugin_catalog(&client).await?;
    let plugin = catalog
        .into_iter()
        .find(|item| item.id == plugin_id)
        .ok_or_else(|| format!("官方插件目录里没有 {plugin_id}"))?;
    let response = send_official_get(&client, &plugin.package.path, "下载官方插件包失败").await?;
    let max_bytes = (plugin.package.size_bytes as usize).min(MAX_OFFICIAL_PLUGIN_BYTES as usize);
    let bytes =
        read_bounded_response(response, max_bytes, "官方插件包", &plugin.package.path).await?;
    if bytes.len() as u64 != plugin.package.size_bytes
        || !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(&plugin.package.sha256)
    {
        return Err("官方插件包与目录校验不一致，请稍后重试".into());
    }
    Ok((plugin, bytes))
}

pub async fn download_official_model_pack(pack_id: &str) -> Result<(OfficialModelPack, Vec<u8>), String> {
    let client = model_download::https_client()?;
    let catalog = fetch_catalog(&client).await?;
    let pack = catalog
        .into_iter()
        .find(|item| item.id == pack_id)
        .ok_or_else(|| format!("官方模型目录里没有 {pack_id}"))?;
    let response = send_official_get(&client, &pack.manifest.path, "下载模型包清单失败").await?;
    let max_bytes = (pack.manifest.size_bytes as usize).min(MAX_MANIFEST_PACK_BYTES as usize);
    let bytes =
        read_bounded_response(response, max_bytes, "模型包清单", &pack.manifest.path).await?;
    if bytes.len() as u64 != pack.manifest.size_bytes
        || !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(&pack.manifest.sha256)
    {
        return Err("模型包清单与官方目录不一致，请稍后重试".into());
    }
    Ok((pack, bytes))
}

/// 从官方插件目录下载并安装经官方内置公钥签名的 `.sayit` 供应商插件（支持首次安装与更新）。
#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) async fn install_official_provider_plugin(
    app: tauri::AppHandle,
    plugin_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    // 复用下载租约实现同 ID 互斥，并阻止安装期间卸载或迁移数据目录。
    let _lease = model_download::begin_download(&plugin_id)?;
    let (plugin, bytes) = download_official_plugin(&plugin_id).await?;
    let path =
        plugin_staging_dir(&app)?.join(format!(".official-plugin-{}.sayit", uuid::Uuid::new_v4()));
    std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
    let precheck_path = path.clone();
    let expected_id = plugin.id.clone();
    let expected_version = plugin.version.clone();
    let precheck_app = app.clone();
    let precheck = tauri::async_runtime::spawn_blocking(move || {
        crate::providers::plugin_package::verify_official_provider_plugin_archive(
            &precheck_app,
            &precheck_path,
            &expected_id,
            &expected_version,
        )
    })
    .await
    .map_err(|error| format!("校验官方插件包任务失败：{error}"))
    .and_then(|result| result);
    if let Err(error) = precheck {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    let _install_guard = PLUGIN_INSTALL_LOCK.lock().await;
    let installed = install_provider_plugin(
        app.clone(),
        path.to_string_lossy().into_owned(),
        None,
        false,
        false,
        state,
    )
    .await;
    let _ = std::fs::remove_file(&path);
    let snapshot = installed?;
    if !snapshot
        .plugins
        .iter()
        .any(|item| item.id == plugin.id && item.version == plugin.version)
    {
        return Err("安装的插件与官方目录的 ID 或版本不一致".into());
    }
    crate::desktop::tray_menu::refresh_now(&app);
    Ok(snapshot)
}

/// 下载并安装签名清单包（官方密钥已内置信任），再按清单下载权重。
#[cfg(not(sayit_sdk_host))]
#[tauri::command]
pub(crate) async fn install_official_model_pack(
    app: tauri::AppHandle,
    pack_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<PluginRegistrySnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    let was_installed_before = state
        .plugin_registry
        .lock()
        .ok()
        .and_then(|registry| registry.model_pack_for_plugin(&pack_id))
        .is_some();
    // 安装会替换模型目录，必须和该包的下载互斥。
    let lease = model_download::begin_download(&pack_id)?;
    let mut cancel_rx = lease.subscribe();
    let client = model_download::https_client()?;
    let catalog = tokio::select! {
        biased;
        _ = model_download::wait_cancel(&mut cancel_rx) => {
            drop(lease);
            return list_provider_plugins(state);
        }
        result = fetch_catalog(&client) => result?,
    };
    let pack = catalog
        .into_iter()
        .find(|pack| pack.id == pack_id)
        .ok_or_else(|| format!("官方模型目录里没有 {pack_id}"))?;
    let response = tokio::select! {
        biased;
        _ = model_download::wait_cancel(&mut cancel_rx) => {
            drop(lease);
            return list_provider_plugins(state);
        }
        result = send_official_get(&client, &pack.manifest.path, "下载模型包清单失败") => result?,
    };
    let max_pack_bytes = (pack.manifest.size_bytes as usize).min(MAX_MANIFEST_PACK_BYTES as usize);
    let bytes = tokio::select! {
        biased;
        _ = model_download::wait_cancel(&mut cancel_rx) => {
            drop(lease);
            return list_provider_plugins(state);
        }
        result = read_bounded_response(response, max_pack_bytes, "模型包清单", &pack.manifest.path) => result?,
    };
    if lease.cancel_action().is_some() {
        drop(lease);
        return list_provider_plugins(state);
    }
    if bytes.len() as u64 != pack.manifest.size_bytes
        || !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(&pack.manifest.sha256)
    {
        return Err("模型包清单与官方目录不一致，请稍后重试".into());
    }
    let path = plugin_staging_dir(&app)?.join(format!(".official-{}.sayit", uuid::Uuid::new_v4()));
    std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
    // 安装前先在暂存区用官方公钥集合前置校验类型、ID 与版本，防止第三方已信任密钥或非模型包覆盖安装。
    let precheck_path = path.clone();
    let expected_id = pack.id.clone();
    let expected_version = pack.version.clone();
    let precheck_app = app.clone();
    let precheck = tauri::async_runtime::spawn_blocking(move || {
        crate::providers::plugin_package::verify_official_model_pack_archive(
            &precheck_app,
            &precheck_path,
            &expected_id,
            &expected_version,
        )
    })
    .await
    .map_err(|error| format!("校验官方模型包任务失败：{error}"))
    .and_then(|result| result);
    if let Err(error) = precheck {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    if lease.cancel_action().is_some() {
        let _ = std::fs::remove_file(&path);
        drop(lease);
        return list_provider_plugins(state);
    }
    // 清单字节在写入前已核对过官方目录的哈希，没有「预览后再确认」这一步，不传预览时的文件标记。
    let installed = install_provider_plugin(
        app.clone(),
        path.to_string_lossy().into_owned(),
        None,
        false,
        false,
        state.clone(),
    )
    .await;
    // 删不掉（如被杀毒软件占用）也不影响安装结果，暂存目录会在下次启动时清空。
    let _ = std::fs::remove_file(&path);
    let snapshot = installed?;
    if !snapshot
        .plugins
        .iter()
        .any(|plugin| plugin.id == pack.id && plugin.version == pack.version)
    {
        return Err("安装的模型包与官方目录的 ID 或版本不一致".into());
    }
    let result =
        download_model_pack_files(app.clone(), pack.id, lease, !was_installed_before, state).await;
    crate::desktop::tray_menu::refresh_now(&app);
    result
}

#[cfg(test)]
mod tests {
    use super::{
        count_newer_installed_versions, is_newer_model_version, parse_plugin_catalog_bytes,
    };
    use std::collections::HashMap;

    #[test]
    fn compares_numeric_model_versions() {
        assert!(is_newer_model_version("2.3.0", "2.2.0"));
        assert!(is_newer_model_version("1.0.10", "1.0.9"));
        assert!(is_newer_model_version("v2.3.0", "2.2.9"));
        assert!(!is_newer_model_version("2.3.0", "2.3.0"));
        assert!(!is_newer_model_version("2.2.0", "2.3.0"));
    }

    #[test]
    fn parses_valid_plugin_catalog_and_rejects_unsafe_paths() {
        let valid = r#"{
          "formatVersion": 1,
          "plugins": [{
            "id": "teleai-xingchen-asr",
            "name": "天翼 AI 星辰语音识别",
            "description": "普通话实时语音识别",
            "version": "1.1.0",
            "sizeBytes": 4500,
            "capabilities": ["asr"],
            "allowedHosts": ["api-maas.teleai.com.cn"],
            "package": {
              "path": "plugins/teleai-xingchen-asr/teleai-xingchen-asr-1.1.0.sayit",
              "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
              "sizeBytes": 4500
            }
          }]
        }"#;
        let plugins =
            parse_plugin_catalog_bytes(valid.as_bytes()).expect("合法官方插件目录应解析通过");
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].id, "teleai-xingchen-asr");

        let count = count_newer_installed_versions(
            vec![("teleai-xingchen-asr".into(), "1.0.0".into())],
            &plugins,
            |p| p.id.as_str(),
            |p| p.version.as_str(),
            &HashMap::new(),
        );
        assert_eq!(count, 1);

        let mut ignored = HashMap::new();
        ignored.insert("teleai-xingchen-asr".into(), "1.1.0".into());
        let ignored_count = count_newer_installed_versions(
            vec![("teleai-xingchen-asr".into(), "1.0.0".into())],
            &plugins,
            |p| p.id.as_str(),
            |p| p.version.as_str(),
            &ignored,
        );
        assert_eq!(ignored_count, 0);

        let bad_path = br#"{
          "formatVersion": 1,
          "plugins": [{
            "id": "evil",
            "name": "Evil",
            "description": "Bad",
            "version": "1.0.0",
            "sizeBytes": 100,
            "package": { "path": "../escape.sayit", "sha256": "aa", "sizeBytes": 100 }
          }]
        }"#;
        assert!(parse_plugin_catalog_bytes(bad_path).is_err());
    }
}
