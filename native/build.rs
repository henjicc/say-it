use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// 桌面端运行时依赖的 sherpa-onnx 共享库清单；增删时同步打包与测试脚本。
const WINDOWS_SHERPA_LIBS: [&str; 4] = [
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll",
    "sherpa-onnx-c-api.dll",
    "sherpa-onnx-cxx-api.dll",
];
const MACOS_SHERPA_LIBS: [&str; 2] = ["libsherpa-onnx-c-api.dylib", "libonnxruntime.dylib"];

fn main() {
    println!("cargo:rustc-check-cfg=cfg(sayit_nsh_native)");
    println!("cargo:rustc-cfg=sayit_nsh_native");
    println!("cargo:rerun-if-changed=../package-lock.json");
    for file in [
        "rules.mjs",
        "i18n.mjs",
        "i18n_extra.json",
        "../shared/builtin-rules.json",
        "../shared/i18n-catalog.json",
        "../shared/smart-templates.json",
        "../shared/subtitle-preview-backdrop.webp",
        "../shared/builtin-punctuation-rule.json",
        "../shared/asr-models.json",
        "../shared/llm-recommended-models.json",
        "../shared/translation-models.json",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let is_desktop = matches!(target_os.as_str(), "windows" | "macos");
    let script = if is_desktop {
        println!("cargo:rerun-if-changed=sdk_meta.mjs");
        "import './rules.mjs'; import './i18n.mjs'; import './sdk_meta.mjs';"
    } else {
        "import './rules.mjs'; import './i18n.mjs';"
    };
    let meta = Command::new("node")
        .args(["--input-type=module", "-e", script])
        .output()
        .expect("需要 Node.js 生成规则、图标与参考价格");
    assert!(
        meta.status.success(),
        "生成本地规则和供应商元数据失败：{}",
        String::from_utf8_lossy(&meta.stderr)
    );
    #[cfg(windows)]
    embed_windows_resources();
    #[cfg(target_os = "macos")]
    build_macos_native_bridge();
    if target_os == "macos" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    }
    distribute_runtime_libs();
}

#[cfg(windows)]
fn embed_windows_resources() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let pkg_version = env::var("CARGO_PKG_VERSION").expect("Cargo 缺少 CARGO_PKG_VERSION");
    assert!(
        pkg_version.is_ascii() && !pkg_version.contains('"') && !pkg_version.contains('\\'),
        "CARGO_PKG_VERSION 包含无法写入 Windows 资源脚本的字符：{pkg_version}"
    );
    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR")
        .expect("Cargo 缺少 CARGO_PKG_VERSION_MAJOR")
        .parse()
        .expect("CARGO_PKG_VERSION_MAJOR 不是有效的 u16 版本号");
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR")
        .expect("Cargo 缺少 CARGO_PKG_VERSION_MINOR")
        .parse()
        .expect("CARGO_PKG_VERSION_MINOR 不是有效的 u16 版本号");
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH")
        .expect("Cargo 缺少 CARGO_PKG_VERSION_PATCH")
        .parse()
        .expect("CARGO_PKG_VERSION_PATCH 不是有效的 u16 版本号");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("Cargo 缺少 OUT_DIR"));
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("Cargo 缺少 CARGO_MANIFEST_DIR"));
    let icon_src = manifest_dir
        .join("..")
        .join("src-tauri")
        .join("icons")
        .join("icon.ico");
    assert!(
        icon_src.is_file(),
        "缺少应用图标 {}，无法生成 Windows PE 资源",
        icon_src.display()
    );
    // 将图标复制到 OUT_DIR 并以纯 ASCII 文件名引用：中文 Windows 下 rc.exe 按 ANSI 代码页解析
    // .rc 内部路径，直接写入含非 ASCII 字符的工作区绝对路径会报 RC2135；embed-resource 固定传
    // `/I <OUT_DIR>`，同目录纯 ASCII 文件名在任意路径下均可稳定解析。
    copy_if_changed(&icon_src, &out_dir.join("icon.ico"), false);

    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity
    version="{major}.{minor}.{patch}.0"
    processorArchitecture="*"
    name="com.henjicc.sayit"
    type="win32"
  />
  <description>SayIt Voice Input &amp; Live Captions</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 and Windows 11 -->
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#
    );
    let manifest_path = out_dir.join("sayit.manifest");
    fs::write(&manifest_path, manifest_xml)
        .unwrap_or_else(|error| panic!("写入 {} 失败：{error}", manifest_path.display()));

    let rc_content = format!(
        r#"#define IDI_ICON1 1
#define VS_VERSION_INFO 1

IDI_ICON1 ICON "icon.ico"

1 24 "sayit.manifest"

VS_VERSION_INFO VERSIONINFO
FILEVERSION {major}, {minor}, {patch}, 0
PRODUCTVERSION {major}, {minor}, {patch}, 0
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
FILEOS 0x00040004
FILETYPE 0x1
FILESUBTYPE 0x0
{{
    BLOCK "StringFileInfo"
    {{
        BLOCK "040904b0"
        {{
            VALUE "CompanyName", "henjicc"
            VALUE "FileDescription", "SayIt Voice Input & Live Captions"
            VALUE "FileVersion", "{pkg_version}"
            VALUE "InternalName", "SayIt"
            VALUE "OriginalFilename", "SayIt.exe"
            VALUE "ProductName", "SayIt"
            VALUE "ProductVersion", "{pkg_version}"
        }}
    }}
    BLOCK "VarFileInfo"
    {{
        VALUE "Translation", 0x0409, 0x04b0
    }}
}}
"#
    );
    let rc_path = out_dir.join("sayit.rc");
    fs::write(&rc_path, rc_content)
        .unwrap_or_else(|error| panic!("写入 {} 失败：{error}", rc_path.display()));

    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}

#[cfg(target_os = "macos")]
fn build_macos_native_bridge() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("../src-tauri/macos/SayItMacBridge.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .warnings(true)
        .compile("sayit_macos_bridge");
    for framework in [
        "AppKit",
        "ApplicationServices",
        "AudioToolbox",
        "AVFoundation",
        "Carbon",
        "CoreAudio",
        "CoreGraphics",
        "CoreMedia",
        "Foundation",
        "IOKit",
        "Metal",
        "ScreenCaptureKit",
        "Vision",
        "WebKit",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rerun-if-changed=../src-tauri/macos/SayItMacBridge.m");
}

/// sherpa-onnx-sys 与 transcribe-cpp（都是直接依赖且声明了 `links`，构建脚本先于本脚本运行）各自产出
/// 共享运行库：前者复制到当前 profile 的输出目录，后者经 `DEP_TRANSCRIBE_CPP_RUNTIME_DIR` 给出所在目录
/// （只有 Windows 以共享库加运行时后端模块的形态构建，macOS 静态链接，没有这个变量）。这里按 profile
/// 隔离集中放到 `<profile_dir>/runtime-libs/`（与清单目录不同时同步一份到
/// `native/target/<profile>/runtime-libs/`），供打包与本地测试脚本分别读取。
fn distribute_runtime_libs() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let sherpa_names: &[&str] = match target_os.as_str() {
        "windows" => &WINDOWS_SHERPA_LIBS,
        "macos" => &MACOS_SHERPA_LIBS,
        _ => return,
    };
    let out_dir = env::var("OUT_DIR").expect("Cargo 缺少 OUT_DIR");
    let profile = env::var("PROFILE").expect("Cargo 缺少 PROFILE");
    let profile_dir = Path::new(&out_dir)
        .ancestors()
        .find(|path| path.file_name() == Some(OsStr::new(&profile)))
        .expect("无法从 OUT_DIR 定位 Cargo profile 输出目录");
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("Cargo 缺少 CARGO_MANIFEST_DIR"));
    // 启用 build.build-dir 或共享依赖缓存时，sherpa-onnx-sys 复制出的运行库可能位于
    // 同级 shared-deps/<profile> 或清单 target/<profile>。
    let shared_deps_profile_dir = profile_dir
        .parent()
        .and_then(|dir| dir.parent())
        .map(|root| root.join("shared-deps").join(&profile));
    let manifest_profile_dir = manifest_dir.join("target").join(&profile);
    let mut sources: Vec<PathBuf> = sherpa_names
        .iter()
        .map(|name| {
            let primary = profile_dir.join(name);
            if primary.is_file() {
                return primary;
            }
            if let Some(shared_dir) = &shared_deps_profile_dir {
                let shared = shared_dir.join(name);
                if shared.is_file() {
                    return shared;
                }
            }
            let fallback = manifest_profile_dir.join(name);
            if fallback.is_file() {
                return fallback;
            }
            primary
        })
        .collect();
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_RUNTIME_DIR");
    let runtime_dir = env::var_os("DEP_TRANSCRIBE_CPP_RUNTIME_DIR");
    if target_os == "windows" && runtime_dir.is_none() {
        panic!("transcribe-cpp 没有给出运行库目录；Windows 必须以 dynamic-backends 形态构建");
    }
    let mut transcribe_sources: Vec<PathBuf> = Vec::new();
    if let Some(runtime_dir) = runtime_dir {
        let entries = fs::read_dir(&runtime_dir).expect("无法读取 transcribe.cpp 运行库目录");
        transcribe_sources.extend(
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension() == Some(OsStr::new("dll"))),
        );
        sources.extend(transcribe_sources.iter().cloned());
    }
    let allow_dev_busy_skip = profile != "release";
    // Windows 开发态的 sayit-nsh.exe 运行在 target/<profile> 下；当配置了 build.build-dir 时，
    // OUT_DIR 对应的 profile_dir 与 manifest_dir/target/<profile> 需同步最新 transcribe/ggml DLL。
    // release 构建一律 fail-closed，仅非 release 的运行目录允许跳过被运行中 dev 进程锁定的旧 DLL。
    if target_os == "windows" && !transcribe_sources.is_empty() {
        let transcribe_names: Vec<&OsStr> = transcribe_sources
            .iter()
            .map(|path| path.file_name().expect("运行库路径缺少文件名"))
            .collect();
        sync_transcribe_libs(
            profile_dir,
            &transcribe_sources,
            &transcribe_names,
            allow_dev_busy_skip,
        );
        if manifest_profile_dir != profile_dir {
            fs::create_dir_all(&manifest_profile_dir)
                .expect("无法创建 target/<profile> 运行库目录");
            sync_transcribe_libs(
                &manifest_profile_dir,
                &transcribe_sources,
                &transcribe_names,
                allow_dev_busy_skip,
            );
        }
    }
    let names: Vec<&OsStr> = sources
        .iter()
        .map(|path| path.file_name().expect("运行库路径缺少文件名"))
        .collect();
    // 按 profile 隔离写到真实 profile 输出目录（兼容 CARGO_TARGET_DIR 与 --target）；
    // 与清单 target/<profile> 不同时额外同步一份，保持打包与本地测试查找兼容。
    sync_runtime_libs_dir(&profile_dir.join("runtime-libs"), &sources, &names);
    if manifest_profile_dir != profile_dir {
        sync_runtime_libs_dir(&manifest_profile_dir.join("runtime-libs"), &sources, &names);
    }
}

fn sync_runtime_libs_dir(stage_dir: &Path, sources: &[PathBuf], names: &[&OsStr]) {
    fs::create_dir_all(stage_dir)
        .unwrap_or_else(|error| panic!("无法创建 {}：{error}", stage_dir.display()));
    for entry in fs::read_dir(stage_dir)
        .unwrap_or_else(|error| panic!("无法读取 {}：{error}", stage_dir.display()))
        .flatten()
    {
        if !names.contains(&entry.file_name().as_os_str()) {
            fs::remove_file(entry.path())
                .unwrap_or_else(|error| panic!("无法删除 {}：{error}", entry.path().display()));
        }
    }
    for (source, name) in sources.iter().zip(names) {
        if !source.is_file() {
            panic!("缺少运行库 {}，无法准备打包", source.display());
        }
        copy_if_changed(source, &stage_dir.join(name), false);
    }
}

fn sync_transcribe_libs(
    dest_dir: &Path,
    sources: &[PathBuf],
    names: &[&OsStr],
    allow_busy_skip: bool,
) {
    if let Ok(entries) = fs::read_dir(dest_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name_lossy = file_name.to_string_lossy();
            let is_transcribe_dll = name_lossy.eq_ignore_ascii_case("transcribe.dll")
                || (name_lossy.to_ascii_lowercase().starts_with("ggml")
                    && name_lossy.to_ascii_lowercase().ends_with(".dll"));
            if is_transcribe_dll && !names.contains(&file_name.as_os_str()) {
                if let Err(error) = fs::remove_file(entry.path()) {
                    if !allow_busy_skip {
                        panic!("无法删除旧运行库 {}：{error}", entry.path().display());
                    }
                    println!(
                        "cargo:warning=旧运行库 {} 正被占用，已跳过本次删除",
                        entry.path().display()
                    );
                }
            }
        }
    }
    for (source, name) in sources.iter().zip(names) {
        if source.is_file() {
            copy_if_changed(source, &dest_dir.join(name), allow_busy_skip);
        }
    }
}

// 内容未变时不重写；仅在显式允许跳过占用（非 release 的运行目录）时对 ERROR_SHARING_VIOLATION 降级为警告。
fn copy_if_changed(source: &Path, dest: &Path, allow_busy_skip: bool) {
    let same_meta = match (fs::metadata(source), fs::metadata(dest)) {
        (Ok(s), Ok(d)) => {
            if s.len() != d.len() {
                false
            } else if s.modified().ok() == d.modified().ok() {
                true
            } else {
                match (fs::read(source), fs::read(dest)) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => false,
                }
            }
        }
        _ => false,
    };
    if !same_meta {
        if let Err(error) = fs::copy(source, dest) {
            #[cfg(windows)]
            if allow_busy_skip && error.raw_os_error() == Some(32) && dest.is_file() {
                println!(
                    "cargo:warning=运行库 {} 正被运行中的进程占用，已跳过本次覆盖",
                    dest.display()
                );
                return;
            }
            let _ = allow_busy_skip;
            panic!(
                "复制 {} 到 {} 失败：{error}",
                source.display(),
                dest.display()
            );
        }
    }
}
