//! 官方模型包目录：从 ModelScope 仓库读取 `catalog.json`，一键安装签名清单包并下载权重。
//! 新增官方模型包只需更新仓库里的目录，不用发版。
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Emitter;

use crate::application::plugin_management::{
    download_model_pack_files, install_provider_plugin, list_provider_plugins,
};
use crate::providers::model_download;
use crate::providers::plugin::{plugin_staging_dir, safe_model_file_path, PluginRegistrySnapshot};
use crate::state::RuntimeState;

pub(crate) const OFFICIAL_MODEL_CATALOG_UPDATED_EVENT: &str = "official-model-catalog-updated";

const REPO_BASE: &str = "https://modelscope.cn/models/henjicc/sayit-models/resolve/master";
const CATALOG_FORMAT_VERSION: u32 = 1;
const MAX_CATALOG_BYTES: usize = 256 * 1024;
const MAX_MANIFEST_PACK_BYTES: u64 = 1024 * 1024;

/// 本次运行最近一次读到的官方目录。主窗口关掉会销毁页面，重开时先拿它显示，再联网刷新。
static LAST_CATALOG: std::sync::Mutex<Option<Vec<OfficialModelPack>>> = std::sync::Mutex::new(None);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    format_version: u32,
    packs: Vec<OfficialModelPack>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OfficialModelPack {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) version: String,
    pub(crate) size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) notes: Option<String>,
    manifest: CatalogFile,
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
        let chunk = chunk.map_err(|error| format!("读取{label}失败：{error}"))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("{label}过大"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn fetch_catalog(client: &reqwest::Client) -> Result<Vec<OfficialModelPack>, String> {
    let response = client
        .get(format!("{REPO_BASE}/catalog.json"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("读取官方模型目录失败：{error}"))?;
    let bytes = read_bounded_response(response, MAX_CATALOG_BYTES, "官方模型目录").await?;
    let catalog: Catalog =
        serde_json::from_slice(&bytes).map_err(|error| format!("官方模型目录格式错误：{error}"))?;
    if catalog.format_version != CATALOG_FORMAT_VERSION {
        return Err("官方模型目录格式已更新，请升级软件".into());
    }
    for pack in &catalog.packs {
        // 只允许普通文件名字符，百分号编码的 `..` 也就无法跳出本仓库。
        if !pack
            .manifest
            .path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
        {
            return Err(format!("官方模型目录路径非法：{}", pack.manifest.path));
        }
        safe_model_file_path(&pack.manifest.path)?;
        if pack.manifest.size_bytes > MAX_MANIFEST_PACK_BYTES {
            return Err(format!("官方模型包清单过大：{}", pack.id));
        }
    }
    Ok(catalog.packs)
}

/// 按点分数字段比较模型包版本号，只有目录版本更高才算有更新。
pub(crate) fn is_newer_model_version(candidate: &str, installed: &str) -> bool {
    let parse = |raw: &str| {
        raw.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let left = parse(candidate);
    let right = parse(installed);
    for index in 0..left.len().max(right.len()) {
        let diff = left.get(index).copied().unwrap_or(0) as i128
            - right.get(index).copied().unwrap_or(0) as i128;
        if diff != 0 {
            return diff > 0;
        }
    }
    false
}

pub(crate) fn cached_official_catalog() -> Option<Vec<OfficialModelPack>> {
    LAST_CATALOG.lock().ok().and_then(|guard| guard.clone())
}

pub(crate) async fn refresh_official_catalog(
    app: &tauri::AppHandle,
) -> Result<Vec<OfficialModelPack>, String> {
    let packs = fetch_catalog(&model_download::https_client()?).await?;
    *LAST_CATALOG.lock().map_err(|_| "官方模型目录缓存锁失败")? = Some(packs.clone());
    let _ = app.emit(OFFICIAL_MODEL_CATALOG_UPDATED_EVENT, &packs);
    crate::desktop::tray_menu::refresh_now(app);
    Ok(packs)
}

/// 统计已安装且存在更高目录版本、且未被用户忽略该版本的本地模型数量（不发网络请求）。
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
    installed
        .into_iter()
        .filter(|(id, version)| {
            catalog.iter().find(|pack| pack.id == *id).is_some_and(|pack| {
                is_newer_model_version(&pack.version, version)
                    && ignored_model_versions
                        .get(id)
                        .is_none_or(|ignored| ignored != &pack.version)
            })
        })
        .count()
}

#[tauri::command]
pub(crate) async fn list_official_model_packs(
    app: tauri::AppHandle,
) -> Result<Vec<OfficialModelPack>, String> {
    refresh_official_catalog(&app).await
}

/// 本次运行里读到过的官方目录；还没读过时为空。不联网。
#[tauri::command]
pub(crate) fn cached_official_model_packs() -> Result<Option<Vec<OfficialModelPack>>, String> {
    Ok(LAST_CATALOG.lock().map_err(|_| "官方模型目录缓存锁失败")?.clone())
}

/// 下载并安装签名清单包（官方密钥已内置信任），再按清单下载权重。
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
        result = client.get(format!("{REPO_BASE}/{}", pack.manifest.path)).send() => {
            result
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("下载模型包清单失败：{error}"))?
        }
    };
    let max_pack_bytes = (pack.manifest.size_bytes as usize).min(MAX_MANIFEST_PACK_BYTES as usize);
    let bytes = tokio::select! {
        biased;
        _ = model_download::wait_cancel(&mut cancel_rx) => {
            drop(lease);
            return list_provider_plugins(state);
        }
        result = read_bounded_response(response, max_pack_bytes, "模型包清单") => result?,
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
    .map_err(|error| format!("校验官方模型包任务失败：{error}"))?;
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
    use super::is_newer_model_version;

    #[test]
    fn compares_numeric_model_versions() {
        assert!(is_newer_model_version("2.3.0", "2.2.0"));
        assert!(is_newer_model_version("1.0.10", "1.0.9"));
        assert!(is_newer_model_version("v2.3.0", "2.2.9"));
        assert!(!is_newer_model_version("2.3.0", "2.3.0"));
        assert!(!is_newer_model_version("2.2.0", "2.3.0"));
    }
}
