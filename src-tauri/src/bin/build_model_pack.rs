use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::{Signer, SigningKey};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildDescriptor {
    manifest: Value,
    #[serde(default)]
    sources: HashMap<String, String>,
}

struct CliArgs {
    descriptor: String,
    output_dir: String,
    key_id: String,
    key_path: String,
    embedded: bool,
}

fn parse_cli_args(args: &[String]) -> Result<CliArgs, String> {
    let mut positional = Vec::new();
    let mut embedded = false;
    for arg in args {
        if arg == "--embedded" {
            embedded = true;
        } else if arg.starts_with("--") {
            return Err(format!("未知参数：{arg}"));
        } else {
            positional.push(arg.clone());
        }
    }
    if positional.len() != 4 {
        return Err(
            "用法：cargo run --features model-pack-builder --bin build_model_pack -- [--embedded] <descriptor.json> <输出目录> <发布者key-id> <Ed25519 PKCS#8 PEM、32字节或Base64私钥文件>"
                .into(),
        );
    }
    Ok(CliArgs {
        descriptor: positional.remove(0),
        output_dir: positional.remove(0),
        key_id: positional.remove(0),
        key_path: positional.remove(0),
        embedded,
    })
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let cli = parse_cli_args(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let descriptor_path = canonical_file(&cli.descriptor)?;
    let output_dir = PathBuf::from(&cli.output_dir);
    let key_id = cli.key_id.trim();
    if key_id.is_empty() {
        return Err("发布者 key-id 不能为空".into());
    }
    let signing_key = load_signing_key(Path::new(&cli.key_path))?;
    let descriptor: BuildDescriptor = serde_json::from_slice(
        &std::fs::read(&descriptor_path).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("模型包描述文件格式错误：{error}"))?;
    let descriptor_dir = descriptor_path.parent().ok_or("描述文件路径无效")?;
    validate_manifest_shape(&descriptor.manifest)?;
    validate_manifest_files(&descriptor.manifest)?;

    let can_manifest_only = supports_manifest_only(&descriptor.manifest);
    let build_embedded = cli.embedded || !can_manifest_only;
    if build_embedded {
        validate_source_map(&descriptor)?;
        ensure_sources_present(&descriptor, descriptor_dir)?;
    } else {
        // 仅生成清单包时不强制要求本地有数 GB 权重；若本地恰好有对应源文件则顺手校验一致性。
        for (path, relative) in &descriptor.sources {
            let source = descriptor_dir.join(relative);
            if source.is_file() {
                validate_source(&descriptor.manifest, path, &source)?;
            }
        }
    }
    std::fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;

    let id = text_field(&descriptor.manifest, "id")?;
    let version = text_field(&descriptor.manifest, "version")?;
    if build_embedded {
        let embedded = output_dir.join(format!("{id}-{version}-embedded.sayit"));
        build_archive(
            &descriptor,
            descriptor_dir,
            key_id,
            &signing_key,
            &embedded,
            true,
        )?;
        println!("{}", embedded.display());
    }
    if can_manifest_only {
        let manifest_only = output_dir.join(format!("{id}-{version}-manifest.sayit"));
        build_archive(
            &descriptor,
            descriptor_dir,
            key_id,
            &signing_key,
            &manifest_only,
            false,
        )?;
        println!("{}", manifest_only.display());
    }
    Ok(())
}

fn validate_manifest_files(manifest: &Value) -> Result<(), String> {
    let files = manifest
        .pointer("/modelPack/files")
        .and_then(Value::as_array)
        .filter(|files| !files.is_empty())
        .ok_or("modelPack.files 必须是非空数组")?;
    for file in files {
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("modelPack.files.path 不能为空")?;
        let size = file.get("sizeBytes").and_then(Value::as_u64).unwrap_or(0);
        if size == 0 {
            return Err(format!("modelPack.files.sizeBytes 必须大于 0：{path}"));
        }
        let hash = file
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("modelPack.files.sha256 必须是 64 位十六进制：{path}"));
        }
    }
    Ok(())
}

fn supports_manifest_only(manifest: &Value) -> bool {
    manifest
        .pointer("/modelPack/files")
        .and_then(Value::as_array)
        .is_some_and(|files| {
            !files.is_empty()
                && files.iter().all(|file| {
                    file.pointer("/download/url")
                        .and_then(Value::as_str)
                        .is_some_and(|url| url.starts_with("https://"))
                })
        })
}

fn build_archive(
    descriptor: &BuildDescriptor,
    descriptor_dir: &Path,
    key_id: &str,
    signing_key: &SigningKey,
    output_path: &Path,
    embedded: bool,
) -> Result<(), String> {
    let declaration = serde_json::to_vec_pretty(&json!({
        "formatVersion": 1,
        "kind": "model-pack",
        "entry": "manifest.json"
    }))
    .map_err(|error| error.to_string())?;
    let mut sources = BTreeMap::<String, PathBuf>::new();
    let mut integrity_files = serde_json::Map::new();
    integrity_files.insert(
        "sayit-package.json".into(),
        Value::String(sha256(&declaration)),
    );
    if embedded {
        for (path, source) in &descriptor.sources {
            let source = descriptor_dir.join(source);
            let hash = validate_source(&descriptor.manifest, path, &source)?;
            integrity_files.insert(path.clone(), Value::String(hash));
            sources.insert(path.clone(), source);
        }
    }

    let mut manifest = descriptor.manifest.clone();
    normalize_manifest_defaults(&mut manifest);
    manifest["integrity"] = json!({ "algorithm": "sha256", "files": integrity_files });
    manifest["signature"] = json!({
        "algorithm": "ed25519",
        "keyId": key_id,
        "publicKey": STANDARD.encode(signing_key.verifying_key().as_bytes()),
        "value": ""
    });
    let signature = signing_key.sign(&signing_payload(&manifest));
    manifest["signature"]["value"] = Value::String(STANDARD.encode(signature.to_bytes()));
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;

    let output = std::fs::File::create(output_path).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipWriter::new(output);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("manifest.json", options)
        .map_err(|error| error.to_string())?;
    zip.write_all(&manifest_bytes)
        .map_err(|error| error.to_string())?;
    zip.start_file("sayit-package.json", options)
        .map_err(|error| error.to_string())?;
    zip.write_all(&declaration)
        .map_err(|error| error.to_string())?;
    for (path, source) in sources {
        zip.start_file(path, options)
            .map_err(|error| error.to_string())?;
        let mut input = std::fs::File::open(&source).map_err(|error| error.to_string())?;
        std::io::copy(&mut input, &mut zip).map_err(|error| error.to_string())?;
    }
    zip.finish().map_err(|error| error.to_string())?;
    Ok(())
}

fn validate_manifest_shape(manifest: &Value) -> Result<(), String> {
    if manifest.get("apiVersion").and_then(Value::as_u64) != Some(5)
        || manifest.pointer("/runtime/kind").and_then(Value::as_str) != Some("model-pack")
        || manifest
            .get("modelPack")
            .and_then(Value::as_object)
            .is_none()
    {
        return Err("描述文件 manifest 必须是 API v5 model-pack".into());
    }
    if manifest.get("integrity").is_some() || manifest.get("signature").is_some() {
        return Err("描述文件不得预先包含 integrity 或 signature".into());
    }
    text_field(manifest, "id")?;
    text_field(manifest, "version")?;
    Ok(())
}

/// 权重文件体积数百 MB，不入库；本地缺失时按描述文件声明的地址补下载。
///
/// 下载后不做校验，交给 `validate_source` 统一按清单 SHA256 复核——下载损坏与
/// 源文件被篡改是同一类问题，只留一处判定。
fn ensure_sources_present(
    descriptor: &BuildDescriptor,
    descriptor_dir: &Path,
) -> Result<(), String> {
    let files = descriptor
        .manifest
        .pointer("/modelPack/files")
        .and_then(Value::as_array)
        .ok_or("modelPack.files 必须是数组")?;
    let mut missing = Vec::new();
    for file in files {
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .ok_or("modelPack.files.path 不能为空")?;
        let relative = descriptor
            .sources
            .get(path)
            .ok_or_else(|| format!("内嵌包缺少模型源文件映射：{path}"))?;
        let source = descriptor_dir.join(relative);
        if source.is_file() {
            continue;
        }
        let url = file
            .pointer("/download/url")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                format!(
                    "模型源文件不存在且描述文件未声明下载地址：{path}\n  期望路径：{}",
                    source.display()
                )
            })?;
        missing.push((path.to_string(), source, url.to_string()));
    }
    if missing.is_empty() {
        return Ok(());
    }
    let runtime =
        tokio::runtime::Runtime::new().map_err(|error| format!("创建下载运行时失败：{error}"))?;
    for (path, source, url) in missing {
        println!("源文件缺失，开始下载 {path}");
        println!("  <- {url}");
        runtime.block_on(download_to(&url, &source))?;
        println!("  -> {}", source.display());
    }
    Ok(())
}

async fn download_to(url: &str, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    // ModelScope 拒绝不带 User-Agent 的大文件请求（HTTP 403）。
    let response = reqwest::Client::builder()
        .user_agent("SayIt")
        .build()
        .map_err(|error| error.to_string())?
        .get(url)
        .send()
        .await
        .map_err(|error| format!("下载请求失败：{error}"))?;
    if !response.status().is_success() {
        return Err(format!("下载失败，HTTP {}：{url}", response.status()));
    }
    let total = response.content_length().unwrap_or(0);
    // 先写 .part，成功后再改名，避免中断留下看起来完整的半截文件。
    let temporary = destination.with_extension("part");
    let mut file = std::fs::File::create(&temporary).map_err(|error| error.to_string())?;
    let mut response = response;
    let mut written = 0u64;
    let mut next_report = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("下载中断：{error}"))?
    {
        file.write_all(&chunk).map_err(|error| error.to_string())?;
        written += chunk.len() as u64;
        if written >= next_report {
            match total {
                0 => println!("     {} MB", written / 1_048_576),
                total => println!(
                    "     {}% ({} / {} MB)",
                    written * 100 / total,
                    written / 1_048_576,
                    total / 1_048_576
                ),
            }
            next_report = written + 32 * 1_048_576;
        }
    }
    drop(file);
    std::fs::rename(&temporary, destination).map_err(|error| error.to_string())
}

fn validate_source_map(descriptor: &BuildDescriptor) -> Result<(), String> {
    let files = descriptor
        .manifest
        .pointer("/modelPack/files")
        .and_then(Value::as_array)
        .ok_or("modelPack.files 必须是数组")?;
    for file in files {
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .ok_or("modelPack.files.path 不能为空")?;
        if !descriptor.sources.contains_key(path) {
            return Err(format!("内嵌包缺少模型源文件映射：{path}"));
        }
    }
    if descriptor.sources.len() != files.len() {
        return Err("sources 必须与 modelPack.files 一一对应".into());
    }
    Ok(())
}

fn normalize_manifest_defaults(manifest: &mut Value) {
    let provider = &mut manifest["provider"];
    if provider.get("authKind").is_none() {
        provider["authKind"] = Value::String("custom".into());
    }
    if provider.get("capabilities").is_none() {
        provider["capabilities"] = json!(["asr"]);
    }
    if provider.get("config").is_none() {
        provider["config"] = json!({});
    }
    if provider.get("configFields").is_none() {
        provider["configFields"] = json!([]);
    }
    if provider.get("actions").is_none() {
        provider["actions"] = json!([]);
    }
    let runtime = &mut manifest["runtime"];
    if runtime.get("hostApiVersion").is_none() {
        runtime["hostApiVersion"] = Value::from(1);
    }
    if runtime.get("permissions").is_none() {
        runtime["permissions"] = json!([]);
    }
    if runtime.get("network").is_none() {
        runtime["network"] = json!({ "allowedHosts": [] });
    }
}

fn validate_source(manifest: &Value, path: &str, source: &Path) -> Result<String, String> {
    let entry = manifest
        .pointer("/modelPack/files")
        .and_then(Value::as_array)
        .and_then(|files| {
            files
                .iter()
                .find(|file| file.get("path").and_then(Value::as_str) == Some(path))
        })
        .ok_or_else(|| format!("sources 包含未在 modelPack.files 声明的路径：{path}"))?;
    let size = std::fs::metadata(source)
        .map_err(|error| format!("读取模型源文件失败 {}：{error}", source.display()))?
        .len();
    if entry.get("sizeBytes").and_then(Value::as_u64) != Some(size) {
        return Err(format!("模型源文件大小与清单不一致：{path}"));
    }
    let expected = entry
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let actual = sha256_file(source)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!("模型源文件 SHA256 与清单不一致：{path}"));
    }
    Ok(actual)
}

fn signing_payload(manifest: &Value) -> Vec<u8> {
    let mut signable = manifest.clone();
    signable["signature"]["value"] = Value::String(String::new());
    let canonical = canonical_json(signable);
    let mut payload = b"sayit-plugin-signature-v1\n".to_vec();
    payload.extend(serde_json::to_vec(&canonical).expect("manifest is serializable"));
    payload
}

fn canonical_json(value: Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(key, value)| (key, canonical_json(value)))
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.into_iter().map(canonical_json).collect()),
        value => value,
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut input = std::fs::File::open(path)
        .map_err(|error| format!("读取模型源文件失败 {}：{error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn canonical_file(value: &str) -> Result<PathBuf, String> {
    Path::new(value)
        .canonicalize()
        .map_err(|error| format!("文件不存在 {value}：{error}"))
}

fn text_field<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("manifest.{key} 不能为空"))
}

fn load_signing_key(path: &Path) -> Result<SigningKey, String> {
    let raw = std::fs::read(path).map_err(|error| format!("读取私钥失败：{error}"))?;
    if raw.starts_with(b"-----BEGIN PRIVATE KEY-----") {
        let pem =
            String::from_utf8(raw).map_err(|error| format!("私钥 PEM 不是 UTF-8：{error}"))?;
        return SigningKey::from_pkcs8_pem(&pem)
            .map_err(|error| format!("解析 Ed25519 PKCS#8 私钥失败：{error}"));
    }
    let bytes = if raw.len() == 32 {
        raw
    } else {
        STANDARD
            .decode(String::from_utf8_lossy(&raw).trim())
            .map_err(|error| format!("私钥文件必须是 32 字节或其 Base64：{error}"))?
    };
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "Ed25519 私钥必须为 32 字节".to_string())?;
    Ok(SigningKey::from_bytes(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_args_defaults_to_manifest_only_and_accepts_embedded_flag() {
        let base = vec![
            "desc.json".to_string(),
            "out".to_string(),
            "pub-1".to_string(),
            "key.pem".to_string(),
        ];
        let parsed = parse_cli_args(&base).expect("base args valid");
        assert!(!parsed.embedded);
        assert_eq!(parsed.descriptor, "desc.json");

        let mut with_flag = vec!["--embedded".to_string()];
        with_flag.extend(base);
        let parsed_emb = parse_cli_args(&with_flag).expect("flag args valid");
        assert!(parsed_emb.embedded);
        assert_eq!(parsed_emb.key_path, "key.pem");
    }

    #[test]
    fn manifest_only_build_succeeds_without_local_weight_files() {
        let tmp = std::env::temp_dir().join(format!(
            "sayit-build-pack-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let descriptor = BuildDescriptor {
            manifest: json!({
                "apiVersion": 5,
                "id": "official.llama-polish-test",
                "name": "Test Polish",
                "version": "1.0.0",
                "provider": { "id": "local-polish-test", "displayName": "Test", "capabilities": ["polish"] },
                "runtime": { "kind": "model-pack" },
                "modelPack": {
                    "engine": "llama-cpp",
                    "files": [{
                        "path": "model.gguf",
                        "sha256": "a".repeat(64),
                        "sizeBytes": 123456,
                        "download": { "url": "https://example.com/model.gguf" }
                    }],
                    "params": { "model": "model.gguf" }
                }
            }),
            sources: HashMap::new(),
        };
        validate_manifest_shape(&descriptor.manifest).unwrap();
        validate_manifest_files(&descriptor.manifest).unwrap();
        assert!(supports_manifest_only(&descriptor.manifest));

        let key = SigningKey::from_bytes(&[7u8; 32]);
        let out = tmp.join("official.llama-polish-test-1.0.0-manifest.sayit");
        build_archive(&descriptor, &tmp, "test-key", &key, &out, false).unwrap();
        assert!(out.is_file());
        assert!(std::fs::metadata(&out).unwrap().len() < 8192);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
