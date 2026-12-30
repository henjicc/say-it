//! 水杉拼音数据按版本校验下载，原有输入法用户词库和设置保留在原目录。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::ime::ImeDownloadProgress;
use crate::state::ImeSettings;

const EMBEDDED_MANIFEST_JSON: &str = include_str!("../../../ime-packs/windows-ime.json");

const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(45);
const DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImePackManifest {
    pub components: ImePackComponents,
}

pub const GRAMMAR_MODEL_FILENAME: &str = "wanxiang-lts-zh-hans.gram";
/// 优先加载的专属轻量输入法模型文件名（顺序代表优先级）。
const PREFERRED_DEDICATED_IME_MODELS: &[&str] = &[
    "SayIt-IME-v1.1-0.6B-Q5_K_M.gguf",
    "SayIt-IME-v1.1-0.6B-Q4_K_M.gguf",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImePackComponents {
    pub dictionary: ComponentManifest,
    pub rerank: ComponentManifest,
    #[serde(default)]
    pub grammar_model: Option<ComponentManifest>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentManifest {
    pub status: String,
    pub version: Option<String>,
    pub files: Vec<ComponentFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentFile {
    pub filename: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// `<data_root>/ime/` 下的标准目录布局。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeDirs {
    pub resources: PathBuf,
    pub user_dir: PathBuf,
    pub cache: PathBuf,
    pub models_dir: PathBuf,
    pub grammar: PathBuf,
    pub generation: String,
}

pub fn load_ime_pack_manifest() -> Result<ImePackManifest, String> {
    serde_json::from_str(EMBEDDED_MANIFEST_JSON)
        .map_err(|e| format!("解析 ime-packs/windows-ime.json 失败：{e}"))
}

pub fn ime_dirs(data_root: &Path, version: &str) -> ImeDirs {
    let root = data_root.join("ime");
    let msime = root.join("msime");
    ImeDirs {
        resources: msime.join("resources").join(version),
        user_dir: msime.join("user"),
        cache: msime.join("cache"),
        models_dir: root.join("models"),
        grammar: root.join("shared").join(GRAMMAR_MODEL_FILENAME),
        generation: format!("dict-{}", version.replace('.', "_")),
    }
}

/// 在 `<data_root>/ime/models/` 中查找已部署的专属轻量输入法 GGUF 模型。
pub fn find_dedicated_ime_model(models_dir: &Path) -> Option<PathBuf> {
    if !models_dir.is_dir() {
        return None;
    }
    for name in PREFERRED_DEDICATED_IME_MODELS {
        let candidate = models_dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let mut others: Vec<PathBuf> = fs::read_dir(models_dir)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().starts_with("sayit-ime-"))
        })
        .collect();
    others.sort();
    others.pop()
}

pub fn default_ime_dirs(data_root: &Path) -> Result<ImeDirs, String> {
    let manifest = load_ime_pack_manifest()?;
    let version = manifest
        .components
        .dictionary
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "清单缺少水杉词库 版本号".to_string())?;
    Ok(ime_dirs(data_root, version))
}

/// 根据 `ImeSettings` 解析实际生效的 `schema_id`（支持全拼与主流双拼映射）。
pub(crate) fn resolve_effective_schema_id(settings: &ImeSettings) -> String {
    if let Some(scheme) = settings
        .shuangpin_scheme
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return match scheme.to_ascii_lowercase().as_str() {
            "flypy" | "xiaohe" | "double_pinyin_flypy" => "double_pinyin_flypy".to_string(),
            "zrm" | "natural" | "ziranma" | "double_pinyin" => "double_pinyin".to_string(),
            "mspy" | "microsoft" | "double_pinyin_mspy" => "double_pinyin_mspy".to_string(),
            "sogou" | "double_pinyin_sogou" => "double_pinyin_sogou".to_string(),
            "abc" | "double_pinyin_abc" => "double_pinyin_abc".to_string(),
            "ziguang" | "double_pinyin_ziguang" => "double_pinyin_ziguang".to_string(),
            "jiajia" | "double_pinyin_jiajia" => "double_pinyin_jiajia".to_string(),
            other => other.to_string(),
        };
    }
    let trimmed = settings.schema_id.trim();
    if trimmed.is_empty() {
        "rime_ice".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn schema_display_name(schema_id: &str) -> &'static str {
    match schema_id {
        "rime_ice" => "水杉全拼",
        "double_pinyin_flypy" => "小鹤双拼",
        "double_pinyin" => "自然码双拼",
        "double_pinyin_mspy" => "微软双拼",
        "double_pinyin_sogou" => "搜狗双拼",
        "double_pinyin_abc" => "智能 ABC 双拼",
        "double_pinyin_ziguang" => "紫光双拼",
        "double_pinyin_jiajia" => "拼音加加双拼",
        _ => "说吧输入法",
    }
}

/// 水杉的拼音库按音节数和首字母分表。只读发行版资源，不读用户学习库。
pub(crate) fn visit_pinyin(
    resources: &Path,
    lengths: std::ops::RangeInclusive<u8>,
    mut visit: impl FnMut(String, String, u32),
) -> rusqlite::Result<()> {
    use rusqlite::{Connection, OpenFlags};
    let db = Connection::open_with_flags(
        resources.join("msime-pinyin.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    for length in lengths {
        for initial in "abcdefghjklmnopqrstwxyz".chars() {
            let mut stmt = db.prepare(&format!(
                "SELECT key, value, weight FROM tbl_{length}_{initial}"
            ))?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                visit(
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, i64>(2)?.max(0) as u32,
                );
            }
        }
    }
    Ok(())
}

pub fn dictionary_ready(dirs: &ImeDirs, dict: &ComponentManifest) -> bool {
    dict.status == "ready"
        && !dict.files.is_empty()
        && dict.files.iter().all(|file| {
            fs::metadata(dirs.resources.join(&file.filename))
                .is_ok_and(|m| m.is_file() && m.len() == file.size)
        })
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("打开 {} 计算 SHA256 失败：{e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取 {} 计算 SHA256 失败：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

async fn download_verified_file<F>(
    client: &reqwest::Client,
    file: &ComponentFile,
    dest: &Path,
    completed_before: u64,
    total_bytes: u64,
    on_progress: &mut F,
) -> Result<(), String>
where
    F: FnMut(ImeDownloadProgress),
{
    if dest.is_file() {
        if let Ok(existing) = sha256_file(dest) {
            if existing.eq_ignore_ascii_case(&file.sha256) {
                on_progress(ImeDownloadProgress {
                    filename: file.filename.clone(),
                    downloaded_bytes: completed_before + file.size,
                    total_bytes,
                });
                return Ok(());
            }
        }
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建下载缓存目录 {} 失败：{e}", parent.display()))?;
    }
    let part = dest.with_extension("part");
    let response = client
        .get(&file.url)
        .send()
        .await
        .map_err(|e| format!("下载 {} 失败：{e}", file.filename))?;
    if !response.status().is_success() {
        return Err(format!(
            "下载 {} 失败：HTTP {}",
            file.filename,
            response.status()
        ));
    }
    if let Some(content_len) = response.content_length() {
        if content_len > file.size {
            return Err(format!(
                "{} 响应体大小超出清单上限（{} > {}）",
                file.filename, content_len, file.size
            ));
        }
    }

    let mut out = tokio::fs::File::create(&part)
        .await
        .map_err(|e| format!("创建临时下载文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut stream = response.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    let mut last_pct: u64 = 0;

    while let Some(chunk) = stream.next().await {
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                drop(out);
                let _ = fs::remove_file(&part);
                return Err(format!("读取 {} 下载流失败：{e}", file.filename));
            }
        };
        downloaded = downloaded.saturating_add(bytes.len() as u64);
        if downloaded > file.size {
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(format!(
                "{} 下载字节数超出清单上限（{} > {}）",
                file.filename, downloaded, file.size
            ));
        }
        hasher.update(&bytes);
        if let Err(e) = out.write_all(&bytes).await {
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(format!("写入临时下载文件失败：{e}"));
        }

        let overall = completed_before + downloaded;
        let pct = if total_bytes > 0 {
            (overall * 100) / total_bytes
        } else {
            100
        };
        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL || pct >= last_pct.saturating_add(2) {
            last_emit = Instant::now();
            last_pct = pct;
            on_progress(ImeDownloadProgress {
                filename: file.filename.clone(),
                downloaded_bytes: overall,
                total_bytes,
            });
        }
    }
    if let Err(e) = out.flush().await {
        drop(out);
        let _ = fs::remove_file(&part);
        return Err(format!("刷盘临时下载文件失败：{e}"));
    }
    drop(out);

    let actual_sha = format!("{:x}", hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(&file.sha256) {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "{} SHA256 校验失败：期望 {}，实际 {}",
            file.filename, file.sha256, actual_sha
        ));
    }
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    if let Err(e) = fs::rename(&part, dest) {
        let _ = fs::remove_file(&part);
        return Err(format!("提交下载文件 {} 失败：{e}", file.filename));
    }
    on_progress(ImeDownloadProgress {
        filename: file.filename.clone(),
        downloaded_bytes: completed_before + file.size,
        total_bytes,
    });
    Ok(())
}

/// 校验并按需补齐水杉数据。代次从版本号派生，学习记录不随资源升级重置。
#[cfg(all(windows, not(sayit_sdk_host)))]
pub(crate) async fn ensure_dictionary_ready<F>(
    app: &tauri::AppHandle,
    on_progress: F,
) -> Result<ImeDirs, String>
where
    F: FnMut(ImeDownloadProgress),
{
    crate::application::data_root::ensure_writable(app)?;
    let data_root = crate::application::data_root::data_root(app)?;
    ensure_dictionary_ready_in(&data_root, on_progress).await
}

#[cfg(windows)]
pub async fn ensure_dictionary_ready_in<F>(
    data_root: &Path,
    on_progress: F,
) -> Result<ImeDirs, String>
where
    F: FnMut(ImeDownloadProgress),
{
    let manifest = load_ime_pack_manifest()?;
    let dict = &manifest.components.dictionary;
    if dict.status != "ready" || dict.files.is_empty() {
        return Err("水杉词库清单尚未就绪".into());
    }
    let dirs = default_ime_dirs(data_root)?;
    ensure_component_files(&dirs.resources, &dict.files, on_progress).await?;
    Ok(dirs)
}

#[cfg(windows)]
pub(super) async fn ensure_component_files(
    dest: &Path,
    files: &[ComponentFile],
    mut on_progress: impl FnMut(ImeDownloadProgress),
) -> Result<(), String> {
    let total_bytes = files.iter().map(|file| file.size).sum();
    let mut completed = 0;
    let https_only = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("输入法资源下载重定向次数过多")
        } else if attempt.url().scheme() != "https" {
            attempt.error("输入法资源下载拒绝降级到非 HTTPS 地址")
        } else {
            attempt.follow()
        }
    });
    let client = reqwest::Client::builder()
        .user_agent("SayIt-IME-Downloader")
        .redirect(https_only)
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .read_timeout(DOWNLOAD_READ_TIMEOUT)
        .timeout(DOWNLOAD_TOTAL_TIMEOUT)
        .build()
        .map_err(|e| format!("创建输入法资源下载客户端失败：{e}"))?;

    for file in files {
        download_verified_file(
            &client,
            file,
            &dest.join(&file.filename),
            completed,
            total_bytes,
            &mut on_progress,
        )
        .await?;
        completed += file.size;
    }
    Ok(())
}

/// 按需下载并 SHA256 校验万象离线语法语言模型到 `<data_root>/ime/shared/wanxiang-lts-zh-hans.gram`。
/// 若本地已存在且校验通过则秒级复用，不重复下载。
#[cfg(all(windows, not(sayit_sdk_host)))]
pub(crate) async fn ensure_grammar_model_ready<F>(
    app: &tauri::AppHandle,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ImeDownloadProgress),
{
    crate::application::data_root::ensure_writable(app)?;
    let data_root = crate::application::data_root::data_root(app)?;
    ensure_grammar_model_ready_in(&data_root, on_progress).await
}

#[cfg(windows)]
pub async fn ensure_grammar_model_ready_in<F>(
    data_root: &Path,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ImeDownloadProgress),
{
    let manifest = load_ime_pack_manifest()?;
    let grammar = manifest
        .components
        .grammar_model
        .as_ref()
        .filter(|g| g.status == "ready")
        .ok_or_else(|| "清单中未配置可用的离线语法语言模型".to_string())?;
    let gram_file = grammar
        .files
        .first()
        .ok_or_else(|| "离线语法语言模型清单缺少文件项".to_string())?;
    let dest = default_ime_dirs(data_root)?.grammar;

    let https_only = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("离线语法模型下载重定向次数过多")
        } else if attempt.url().scheme() != "https" {
            attempt.error("离线语法模型下载拒绝降级到非 HTTPS 地址")
        } else {
            attempt.follow()
        }
    });
    let client = reqwest::Client::builder()
        .user_agent("SayIt-IME-Downloader")
        .redirect(https_only)
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .read_timeout(Duration::from_secs(90))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|e| format!("创建离线语法模型下载客户端失败：{e}"))?;

    download_verified_file(
        &client,
        gram_file,
        &dest,
        0,
        gram_file.size,
        &mut on_progress,
    )
    .await?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_pins_msime_dictionary_resources() {
        let dict = load_ime_pack_manifest().unwrap().components.dictionary;
        let dirs = default_ime_dirs(Path::new("example")).unwrap();
        assert_eq!(dirs.generation, "dict-2_1_2");
        assert!(dirs.resources.starts_with("example/ime/msime/resources"));
        assert!(!dirs.user_dir.starts_with("example/ime/user"));
        for name in [
            "msime-pinyin.db",
            "msime-english.db",
            "msime-bigram.bin",
            "msime-trigram.bin",
            "msime-scowl_Copyright.txt",
        ] {
            let file = dict.files.iter().find(|f| f.filename == name).unwrap();
            assert!(file.url.starts_with(
                "https://github.com/metasequoiaime/msime-dictionary/releases/download/"
            ));
            assert_eq!(file.sha256.len(), 64);
            assert!(file.size > 0);
        }
    }

    #[test]
    fn schema_resolution_supports_full_and_shuangpin_schemes() {
        let mut s = ImeSettings::default();
        assert_eq!(resolve_effective_schema_id(&s), "rime_ice");

        s.shuangpin_scheme = Some("flypy".into());
        assert_eq!(resolve_effective_schema_id(&s), "double_pinyin_flypy");

        s.shuangpin_scheme = Some("zrm".into());
        assert_eq!(resolve_effective_schema_id(&s), "double_pinyin");

        s.shuangpin_scheme = Some("mspy".into());
        assert_eq!(resolve_effective_schema_id(&s), "double_pinyin_mspy");
    }

    #[test]
    fn find_dedicated_ime_model_prefers_v11_q5_and_falls_back_to_latest_sayit_ime_gguf() {
        let dir = std::env::temp_dir().join(format!("sayit-ime-models-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(find_dedicated_ime_model(&dir), None);

        let fallback = dir.join("SayIt-IME-v1.0-0.6B-Q4_K_M.gguf");
        fs::write(&fallback, b"stub").unwrap();
        assert_eq!(find_dedicated_ime_model(&dir), Some(fallback));

        let q4 = dir.join("SayIt-IME-v1.1-0.6B-Q4_K_M.gguf");
        fs::write(&q4, b"stub").unwrap();
        assert_eq!(find_dedicated_ime_model(&dir), Some(q4));

        let q5 = dir.join("SayIt-IME-v1.1-0.6B-Q5_K_M.gguf");
        fs::write(&q5, b"stub").unwrap();
        assert_eq!(find_dedicated_ime_model(&dir), Some(q5));

        let _ = fs::remove_dir_all(&dir);
    }
}
