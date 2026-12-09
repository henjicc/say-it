//! 输入法运行库（`rime.dll`）与雾凇词库包托管、目录布局与零 YAML 自动补丁生成。

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::ime::ImeDownloadProgress;
use crate::state::ImeSettings;

const EMBEDDED_MANIFEST_JSON: &str = include_str!("../../../ime-packs/windows-ime.json");
const MANAGED_HEADER: &str = "# managed-by: sayit-ime\n";
const SHARED_VERSION_STAMP: &str = ".sayit-dict-version";

const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(45);
const DOWNLOAD_TOTAL_TIMEOUT: Duration = Duration::from_secs(300);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// 所有由「说吧！」托管模糊音补丁的内置拼音方案。
const MANAGED_PINYIN_SCHEMAS: &[&str] = &[
    "rime_ice",
    "double_pinyin_flypy",
    "double_pinyin",
    "double_pinyin_mspy",
    "double_pinyin_sogou",
    "double_pinyin_abc",
    "double_pinyin_ziguang",
    "double_pinyin_jiajia",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImePackManifest {
    pub(crate) components: ImePackComponents,
}

pub(crate) const GRAMMAR_MODEL_LANGUAGE: &str = "wanxiang-lts-zh-hans";
pub(crate) const GRAMMAR_MODEL_FILENAME: &str = "wanxiang-lts-zh-hans.gram";
/// 优先加载的专属轻量输入法模型文件名（顺序代表优先级）。
const PREFERRED_DEDICATED_IME_MODELS: &[&str] = &[
    "SayIt-IME-v1.1-0.6B-Q5_K_M.gguf",
    "SayIt-IME-v1.1-0.6B-Q4_K_M.gguf",
];

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImePackComponents {
    pub(crate) librime: ComponentManifest,
    pub(crate) dictionary: ComponentManifest,
    #[serde(default)]
    pub(crate) grammar_model: Option<ComponentManifest>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComponentManifest {
    pub(crate) id: String,
    pub(crate) status: String,
    pub(crate) version: Option<String>,
    pub(crate) source_commit: Option<String>,
    #[serde(default)]
    pub(crate) files: Vec<ComponentFile>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ComponentFile {
    pub(crate) arch: String,
    pub(crate) filename: String,
    #[serde(default)]
    pub(crate) extract_target: Option<String>,
    pub(crate) url: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

/// `<data_root>/ime/` 下的标准目录布局。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ImeDirs {
    pub(crate) root: PathBuf,
    pub(crate) runtime_dir: PathBuf,
    pub(crate) shared_dir: PathBuf,
    pub(crate) user_dir: PathBuf,
    pub(crate) log_dir: PathBuf,
    pub(crate) models_dir: PathBuf,
    pub(crate) rime_dll_path: PathBuf,
}

pub(crate) fn load_ime_pack_manifest() -> Result<ImePackManifest, String> {
    serde_json::from_str(EMBEDDED_MANIFEST_JSON)
        .map_err(|e| format!("解析 ime-packs/windows-ime.json 失败：{e}"))
}

pub(crate) fn ime_dirs(data_root: &Path, librime_version: &str) -> ImeDirs {
    let root = data_root.join("ime");
    let runtime_dir = root.join("runtime").join(librime_version);
    let shared_dir = root.join("shared");
    let user_dir = root.join("user");
    let log_dir = root.join("logs");
    let models_dir = root.join("models");
    let rime_dll_path = runtime_dir.join("rime.dll");
    ImeDirs {
        root,
        runtime_dir,
        shared_dir,
        user_dir,
        log_dir,
        models_dir,
        rime_dll_path,
    }
}

/// 在 `<data_root>/ime/models/` 中查找已部署的专属轻量输入法 GGUF 模型。
pub(crate) fn find_dedicated_ime_model(models_dir: &Path) -> Option<PathBuf> {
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

pub(crate) fn default_ime_dirs(data_root: &Path) -> Result<ImeDirs, String> {
    let manifest = load_ime_pack_manifest()?;
    let version = manifest
        .components
        .librime
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "清单缺少 librime 版本号".to_string())?;
    Ok(ime_dirs(data_root, version))
}

/// 根据 `ImeSettings` 解析实际生效的 Rime `schema_id`（支持全拼与主流双拼映射）。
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
        "rime_ice" => "雾凇拼音",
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

/// 根据 `ImeSettings` 生成 `default.custom.yaml`，零暴露手写配置文件。
pub(crate) fn generate_default_custom_yaml(settings: &ImeSettings) -> String {
    let normalized = settings.clone().normalized();
    let active_schema = resolve_effective_schema_id(&normalized);
    let mut ordered_schemas = vec![active_schema.as_str()];
    for candidate in [
        "rime_ice",
        "double_pinyin_flypy",
        "double_pinyin",
        "double_pinyin_mspy",
    ] {
        if !ordered_schemas.contains(&candidate) {
            ordered_schemas.push(candidate);
        }
    }
    let shift_action = if normalized.shift_toggle_en {
        "commit_code"
    } else {
        "noop"
    };

    let mut out = String::from(MANAGED_HEADER);
    out.push_str("patch:\n");
    out.push_str("  schema_list:\n");
    for schema in ordered_schemas {
        out.push_str(&format!("    - schema: {schema}\n"));
    }
    out.push_str(&format!("  menu/page_size: {}\n", normalized.page_size));
    out.push_str("  ascii_composer/good_old_caps_lock: true\n");
    out.push_str(&format!(
        "  ascii_composer/switch_key/Shift_L: {shift_action}\n"
    ));
    out.push_str("  ascii_composer/switch_key/Shift_R: noop\n");
    out
}

/// 检查共享词库目录是否已就绪万象离线语法语言模型（`.gram`）。
pub(crate) fn is_grammar_model_present(shared_dir: &Path) -> bool {
    shared_dir.join(GRAMMAR_MODEL_FILENAME).is_file()
}

/// 生成方案级自定义补丁（`<schema_id>.custom.yaml`）：
/// - 全拼 `rime_ice` 始终附加零冲突 QWERTY 邻键纠错规则（如 `shiuo → shuo`）；
/// - 开启模糊音时仅叠加前后鼻音容错（不混同零惩罚声母 `z/zh`、`l/n`、`f/h`，避免高频误词）；
/// - 启用且存在万象 `.gram` 模型时挂载 `librime-octagram` 同步语法语言模型（1~2ms 不跳动）。
pub(crate) fn generate_schema_custom_yaml(
    schema_id: &str,
    fuzzy_enabled: bool,
    grammar_enabled: bool,
) -> Option<String> {
    if !MANAGED_PINYIN_SCHEMAS.contains(&schema_id) {
        return None;
    }
    let mut algebra_rules: Vec<&'static str> = Vec::new();
    // 全拼补充零冲突的 uo/ue 邻键误触容错（`i` 紧邻 `u`/`o`，如 `na ni shiu o` → `那你说`）。
    if schema_id == "rime_ice" {
        algebra_rules.extend_from_slice(&[
            "derive/^([dtnlgkhzcs]h?)uo$/$1iuo/",
            "derive/^([dtnlgkhzcs]h?)uo$/$1uio/",
            "derive/^([jqxy])ue$/$1iue/",
            "derive/^([jqxy])ue$/$1uie/",
        ]);
    }
    if fuzzy_enabled {
        // 仅保留前后鼻音容错：Rime 的 `derive` 无权重惩罚，若把 z/zh、c/ch、s/sh、l/n、f/h
        // 一刀切混同，会导致 `zongyou→中有`、`gongneng→功率` 等高频词被强高频异声母字碾压。
        algebra_rules.extend_from_slice(&[
            "derive/ang$/an/",
            "derive/an$/ang/",
            "derive/eng$/en/",
            "derive/en$/eng/",
            "derive/in$/ing/",
            "derive/ing$/in/",
            "derive/ian$/iang/",
            "derive/iang$/ian/",
            "derive/uan$/uang/",
            "derive/uang$/uan/",
        ]);
    }
    if algebra_rules.is_empty() && !grammar_enabled {
        return None;
    }

    let mut out = String::from(MANAGED_HEADER);
    out.push_str("patch:\n");
    if !algebra_rules.is_empty() {
        out.push_str("  \"speller/algebra/+\":\n");
        for rule in algebra_rules {
            out.push_str(&format!("    - {rule}\n"));
        }
    }
    if grammar_enabled {
        out.push_str(&format!("  grammar/language: {GRAMMAR_MODEL_LANGUAGE}\n"));
        out.push_str("  grammar/collocation_max_length: 6\n");
        out.push_str("  grammar/collocation_min_length: 2\n");
        out.push_str("  grammar/collocation_penalty: -14\n");
        out.push_str("  grammar/non_collocation_penalty: -6\n");
        out.push_str("  grammar/weak_collocation_penalty: -100\n");
        out.push_str("  grammar/rear_penalty: -18\n");
        out.push_str("  translator/contextual_suggestions: true\n");
        out.push_str("  translator/max_homophones: 8\n");
        out.push_str("  translator/max_homographs: 8\n");
    }
    Some(out)
}

fn write_if_changed(path: &Path, content: &str) -> Result<bool, String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing == content {
            return Ok(false);
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    Ok(true)
}

fn remove_if_managed(path: &Path) -> Result<bool, String> {
    if !path.is_file() {
        return Ok(false);
    }
    let content = fs::read_to_string(path).unwrap_or_default();
    if !content.starts_with(MANAGED_HEADER) {
        return Ok(false);
    }
    fs::remove_file(path).map_err(|e| format!("清理旧补丁 {} 失败：{e}", path.display()))?;
    Ok(true)
}

/// 将 `ImeSettings` 同步为 `<data_root>/ime/user/` 下的 YAML 补丁；返回是否有文件变更。
pub(crate) fn sync_user_patches(
    user_dir: &Path,
    shared_dir: &Path,
    settings: &ImeSettings,
) -> Result<bool, String> {
    fs::create_dir_all(user_dir)
        .map_err(|e| format!("创建输入法用户目录 {} 失败：{e}", user_dir.display()))?;

    let mut changed = false;
    let default_yaml = generate_default_custom_yaml(settings);
    changed |= write_if_changed(&user_dir.join("default.custom.yaml"), &default_yaml)?;

    let active_schema = resolve_effective_schema_id(settings);
    let grammar_active = settings.grammar_model_enabled && is_grammar_model_present(shared_dir);
    for &schema in MANAGED_PINYIN_SCHEMAS {
        let patch_path = user_dir.join(format!("{schema}.custom.yaml"));
        if schema == active_schema {
            if let Some(schema_yaml) =
                generate_schema_custom_yaml(schema, settings.fuzzy_pinyin, grammar_active)
            {
                changed |= write_if_changed(&patch_path, &schema_yaml)?;
            } else {
                changed |= remove_if_managed(&patch_path)?;
            }
        } else {
            changed |= remove_if_managed(&patch_path)?;
        }
    }

    Ok(changed)
}

/// 检查共享词库目录是否已包含与清单版本一致的雾凇词库。
pub(crate) fn is_dictionary_extracted(shared_dir: &Path, expected_version: &str) -> bool {
    let stamp = shared_dir.join(SHARED_VERSION_STAMP);
    let has_schema = shared_dir.join("rime_ice.schema.yaml").is_file()
        && shared_dir.join("default.yaml").is_file();
    if !has_schema {
        return false;
    }
    fs::read_to_string(stamp)
        .map(|v| v.trim() == expected_version)
        .unwrap_or(false)
}

const MAX_DICT_ZIP_ENTRIES: usize = 4_096;
const MAX_DICT_ZIP_BYTES: u64 = 512 * 1024 * 1024;

/// 安全解压雾凇拼音 `.zip` 到 `shared_dir`（阻断路径穿越、符号链接与 Zip Bomb），并在完成后写入版本标记。
pub(crate) fn extract_dictionary_zip(
    zip_path: &Path,
    shared_dir: &Path,
    version: &str,
) -> Result<(), String> {
    fs::create_dir_all(shared_dir)
        .map_err(|e| format!("创建词库目录 {} 失败：{e}", shared_dir.display()))?;
    let file = fs::File::open(zip_path)
        .map_err(|e| format!("打开词库压缩包 {} 失败：{e}", zip_path.display()))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("解析词库 zip 失败：{e}"))?;
    if archive.len() > MAX_DICT_ZIP_ENTRIES {
        return Err(format!("词库包条目数超过上限（{MAX_DICT_ZIP_ENTRIES}）"));
    }

    let mut extracted_bytes = 0u64;
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("读取 zip 条目 #{idx} 失败：{e}"))?;
        if entry.is_symlink() {
            return Err(format!("词库包不能包含符号链接：{}", entry.name()));
        }
        let Some(rel_path) = entry.enclosed_name().map(PathBuf::from) else {
            return Err(format!("词库包包含非法路径条目：{}", entry.name()));
        };
        let dest = shared_dir.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&dest)
                .map_err(|e| format!("创建词库子目录 {} 失败：{e}", dest.display()))?;
        } else {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("创建词库目录 {} 失败：{e}", parent.display()))?;
            }
            let mut out = fs::File::create(&dest)
                .map_err(|e| format!("写出词库文件 {} 失败：{e}", dest.display()))?;
            let remaining = MAX_DICT_ZIP_BYTES.saturating_sub(extracted_bytes);
            let mut limited = entry.take(remaining.saturating_add(1));
            let written = io::copy(&mut limited, &mut out)
                .map_err(|e| format!("解压词库文件 {} 失败：{e}", dest.display()))?;
            extracted_bytes = extracted_bytes.saturating_add(written);
            if extracted_bytes > MAX_DICT_ZIP_BYTES {
                let _ = fs::remove_file(&dest);
                return Err("词库包解压体积超过 512 MiB 上限".into());
            }
        }
    }

    fs::write(shared_dir.join(SHARED_VERSION_STAMP), version)
        .map_err(|e| format!("写入词库版本标记失败：{e}"))?;
    Ok(())
}

/// 从官方 `librime` `.7z` 压缩包提取目标动态库（如 `dist/lib/rime.dll`）至指定路径。
#[cfg(windows)]
pub(crate) fn extract_rime_dll_from_7z(
    archive_path: &Path,
    target_entry: &str,
    dest_dll: &Path,
) -> Result<(), String> {
    if let Some(parent) = dest_dll.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建 librime 运行库目录 {} 失败：{e}", parent.display()))?;
    }
    let normalized_target = target_entry.replace('\\', "/").to_ascii_lowercase();
    let part_path = dest_dll.with_extension("dll.part");
    let mut reader = sevenz_rust::SevenZReader::open(archive_path, sevenz_rust::Password::empty())
        .map_err(|e| format!("打开 librime 7z 归档 {} 失败：{e}", archive_path.display()))?;

    let mut extracted = false;
    reader
        .for_each_entries(|entry, src| {
            let name = entry.name().replace('\\', "/").to_ascii_lowercase();
            if !entry.is_directory() && name == normalized_target {
                let mut out = fs::File::create(&part_path)?;
                io::copy(src, &mut out)?;
                extracted = true;
                // 目标文件已完整落盘，无需继续解压后续固实块条目。
                return Ok(false);
            }
            if !entry.is_directory() {
                // 固实 7z 归档需顺序读完前置条目以推进解压流并通过条目 CRC 校验。
                io::copy(src, &mut io::sink())?;
            }
            Ok(true)
        })
        .map_err(|e| {
            let _ = fs::remove_file(&part_path);
            format!("解压 librime 7z 失败：{e}")
        })?;

    if !extracted {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "归档 {} 中未找到目标文件 {target_entry}",
            archive_path.display()
        ));
    }

    if dest_dll.exists() {
        let _ = fs::remove_file(dest_dll);
    }
    if let Err(e) = fs::rename(&part_path, dest_dll) {
        let _ = fs::remove_file(&part_path);
        return Err(format!("提交解压后的 {} 失败：{e}", dest_dll.display()));
    }
    Ok(())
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

/// 按需下载、SHA256 校验并解压 `librime` 运行库与雾凇拼音词库包到 `<data_root>/ime/`。
#[cfg(windows)]
pub(crate) async fn ensure_runtime_and_dictionary_ready<F>(
    app: &tauri::AppHandle,
    mut on_progress: F,
) -> Result<ImeDirs, String>
where
    F: FnMut(ImeDownloadProgress),
{
    crate::application::data_root::ensure_writable(app)?;
    let data_root = crate::application::data_root::data_root(app)?;
    let manifest = load_ime_pack_manifest()?;

    let librime = &manifest.components.librime;
    let dict = &manifest.components.dictionary;
    if librime.status != "ready" || dict.status != "ready" {
        return Err("输入法核心引擎或词库清单尚未就绪".to_string());
    }
    let librime_ver = librime
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "清单缺少 librime 版本号".to_string())?;
    let dict_ver = dict
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "清单缺少词库版本号".to_string())?;

    let librime_file = librime
        .files
        .iter()
        .find(|f| f.arch == "x64")
        .ok_or_else(|| "清单缺少 librime x64 文件项".to_string())?;
    let dict_file = dict
        .files
        .first()
        .ok_or_else(|| "清单缺少词库包文件项".to_string())?;

    let dirs = ime_dirs(&data_root, librime_ver);
    fs::create_dir_all(&dirs.user_dir)
        .map_err(|e| format!("创建输入法用户目录失败：{e}"))?;
    fs::create_dir_all(&dirs.log_dir)
        .map_err(|e| format!("创建输入法日志目录失败：{e}"))?;

    let need_dll = !dirs.rime_dll_path.is_file();
    let need_dict = !is_dictionary_extracted(&dirs.shared_dir, dict_ver);
    if !need_dll && !need_dict {
        return Ok(dirs);
    }

    let downloads_dir = dirs.root.join("downloads");
    let total_bytes = (if need_dll { librime_file.size } else { 0 })
        + (if need_dict { dict_file.size } else { 0 });
    let mut completed = 0u64;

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

    if need_dll {
        let archive_path = downloads_dir.join(&librime_file.filename);
        download_verified_file(
            &client,
            librime_file,
            &archive_path,
            completed,
            total_bytes,
            &mut on_progress,
        )
        .await?;
        completed += librime_file.size;

        let target = librime_file
            .extract_target
            .clone()
            .unwrap_or_else(|| "dist/lib/rime.dll".to_string());
        let dest = dirs.rime_dll_path.clone();
        let src = archive_path.clone();
        tokio::task::spawn_blocking(move || extract_rime_dll_from_7z(&src, &target, &dest))
            .await
            .map_err(|e| format!("等待解压 rime.dll 失败：{e}"))??;
        let _ = fs::remove_file(&archive_path);
    }

    if need_dict {
        let zip_path = downloads_dir.join(&dict_file.filename);
        download_verified_file(
            &client,
            dict_file,
            &zip_path,
            completed,
            total_bytes,
            &mut on_progress,
        )
        .await?;

        let shared = dirs.shared_dir.clone();
        let ver = dict_ver.to_string();
        let src = zip_path.clone();
        tokio::task::spawn_blocking(move || extract_dictionary_zip(&src, &shared, &ver))
            .await
            .map_err(|e| format!("等待解压词库包失败：{e}"))??;
        let _ = fs::remove_file(&zip_path);
    }

    Ok(dirs)
}

/// 按需下载并 SHA256 校验万象离线语法语言模型到 `<data_root>/ime/shared/wanxiang-lts-zh-hans.gram`。
/// 若本地已存在且校验通过则秒级复用，不重复下载。
#[cfg(windows)]
pub(crate) async fn ensure_grammar_model_ready<F>(
    app: &tauri::AppHandle,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ImeDownloadProgress),
{
    crate::application::data_root::ensure_writable(app)?;
    let data_root = crate::application::data_root::data_root(app)?;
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
    let dirs = default_ime_dirs(&data_root)?;
    fs::create_dir_all(&dirs.shared_dir)
        .map_err(|e| format!("创建共享词库目录失败：{e}"))?;
    let dest = dirs.shared_dir.join(&gram_file.filename);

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
    use std::io::Write;

    #[test]
    fn manifest_contains_ready_librime_and_dictionary_with_real_hashes() {
        let manifest = load_ime_pack_manifest().unwrap();
        let librime = &manifest.components.librime;
        assert_eq!(librime.id, "rime-librime");
        assert_eq!(librime.status, "ready");
        assert!(librime.version.as_deref().is_some_and(|v| !v.is_empty()));
        assert!(librime.source_commit.as_deref().is_some_and(|c| c.len() == 40));
        let dll_pkg = librime.files.iter().find(|f| f.arch == "x64").unwrap();
        assert_eq!(dll_pkg.sha256.len(), 64);
        assert!(dll_pkg.size > 0);
        assert!(dll_pkg.url.starts_with("https://github.com/rime/librime/releases/download/"));

        let dict = &manifest.components.dictionary;
        assert_eq!(dict.id, "rime-ice");
        assert_eq!(dict.status, "ready");
        assert!(dict.version.as_deref().is_some_and(|v| !v.is_empty()));
        assert!(dict.source_commit.as_deref().is_some_and(|c| c.len() == 40));
        let dict_pkg = dict.files.first().unwrap();
        assert_eq!(dict_pkg.sha256.len(), 64);
        assert!(dict_pkg.size > 0);
        assert!(dict_pkg.url.starts_with("https://github.com/iDvel/rime-ice/releases/download/"));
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
    fn sync_user_patches_generates_default_typo_fuzzy_and_grammar_cleanly() {
        let dir = std::env::temp_dir().join(format!("sayit-ime-patch-{}", uuid::Uuid::new_v4()));
        let shared = dir.join("shared");
        fs::create_dir_all(&shared).unwrap();
        let mut settings = ImeSettings::default();
        settings.page_size = 7;
        settings.shuangpin_scheme = Some("flypy".into());
        settings.fuzzy_pinyin = true;
        settings.shift_toggle_en = false;

        assert!(sync_user_patches(&dir, &shared, &settings).unwrap());
        // 第二次相同配置应为幂等（无文件变更，不触发多余重部署）。
        assert!(!sync_user_patches(&dir, &shared, &settings).unwrap());

        let default_yaml = fs::read_to_string(dir.join("default.custom.yaml")).unwrap();
        assert!(default_yaml.contains("- schema: double_pinyin_flypy"));
        assert!(default_yaml.contains("menu/page_size: 7"));
        assert!(default_yaml.contains("Shift_L: noop"));

        let fuzzy_path = dir.join("double_pinyin_flypy.custom.yaml");
        assert!(fuzzy_path.is_file());
        let fuzzy_yaml = fs::read_to_string(&fuzzy_path).unwrap();
        assert!(fuzzy_yaml.contains("derive/ang$/an/"));
        assert!(!fuzzy_yaml.contains("derive/^([zcs])h/$1/"));
        assert!(!fuzzy_yaml.contains("derive/^l/n/"));

        // 关闭模糊音后双拼托管补丁文件自动清理。
        settings.fuzzy_pinyin = false;
        assert!(sync_user_patches(&dir, &shared, &settings).unwrap());
        assert!(!fuzzy_path.exists());

        // 切回全拼时默认自带零冲突邻键纠错（shiuo → shuo），且仅在 .gram 文件存在时启用语法模型。
        settings.shuangpin_scheme = None;
        settings.grammar_model_enabled = true;
        assert!(sync_user_patches(&dir, &shared, &settings).unwrap());
        let ice_path = dir.join("rime_ice.custom.yaml");
        let ice_without_gram = fs::read_to_string(&ice_path).unwrap();
        assert!(ice_without_gram.contains("derive/^([dtnlgkhzcs]h?)uo$/$1iuo/"));
        assert!(!ice_without_gram.contains("grammar/language:"));

        fs::write(shared.join(GRAMMAR_MODEL_FILENAME), b"stub").unwrap();
        assert!(sync_user_patches(&dir, &shared, &settings).unwrap());
        let ice_with_gram = fs::read_to_string(&ice_path).unwrap();
        assert!(ice_with_gram.contains("grammar/language: wanxiang-lts-zh-hans"));
        assert!(ice_with_gram.contains("translator/contextual_suggestions: true"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_dictionary_zip_unpacks_files_and_writes_version_stamp() {
        let dir = std::env::temp_dir().join(format!("sayit-ime-zip-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("sample.zip");
        {
            let file = fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            writer.start_file("default.yaml", opts).unwrap();
            writer.write_all(b"schema_list: []\n").unwrap();
            writer.start_file("rime_ice.schema.yaml", opts).unwrap();
            writer.write_all(b"schema:\n  schema_id: rime_ice\n").unwrap();
            writer.finish().unwrap();
        }
        let shared = dir.join("shared");
        extract_dictionary_zip(&zip_path, &shared, "2026.06.30").unwrap();
        assert!(is_dictionary_extracted(&shared, "2026.06.30"));
        assert!(!is_dictionary_extracted(&shared, "other-version"));

        let _ = fs::remove_dir_all(&dir);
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

    #[cfg(windows)]
    #[test]
    fn extract_rime_dll_from_real_7z_when_env_provided() {
        let Ok(archive) = std::env::var("SAYIT_TEST_RIME_7Z") else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("sayit-ime-7z-{}", uuid::Uuid::new_v4()));
        let dest = dir.join("rime.dll");
        extract_rime_dll_from_7z(Path::new(&archive), "dist/lib/rime.dll", &dest).unwrap();
        assert!(dest.is_file());
        assert!(fs::metadata(&dest).unwrap().len() > 1_000_000);
        let _ = fs::remove_dir_all(&dir);
    }
}
