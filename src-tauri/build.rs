fn main() {
    build_sdk_runtime_bridge();
    #[cfg(target_os = "macos")]
    build_macos_native_bridge();
    distribute_runtime_libs();
    // sherpa-onnx 的共享运行库由 sherpa-onnx-sys 复制到可执行文件同目录；
    // 给 Linux 二进制加上 $ORIGIN 搜索路径，免去 LD_LIBRARY_PATH。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib");
        // rpm/deb 安装布局：/usr/bin/SayIt 与 /usr/lib/sayit/*.so
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/sayit");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib64/sayit");
    }
    tauri_build::build()
}

/// 增删运行库时同步 tauri.macos.conf.json 的 frameworks 与 nsis-hooks.nsh 的删除清单；
/// Windows 的打包资源按通配符取 target/runtime-libs 下全部 DLL。
const WINDOWS_SHERPA_LIBS: [&str; 4] = [
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll",
    "sherpa-onnx-c-api.dll",
    "sherpa-onnx-cxx-api.dll",
];
const MACOS_SHERPA_LIBS: [&str; 2] = ["libsherpa-onnx-c-api.dylib", "libonnxruntime.dylib"];
const LINUX_SHERPA_LIBS: [&str; 2] = ["libsherpa-onnx-c-api.so", "libonnxruntime.so"];

fn build_sdk_runtime_bridge() {
    let out_dir = std::env::var("OUT_DIR").expect("Cargo 缺少 OUT_DIR");
    let output = std::path::Path::new(&out_dir).join("sayit-ai-sdk-runtime");
    let status = std::process::Command::new("node")
        .arg("../scripts/build-ai-sdk-runtime.mjs")
        .arg(&output)
        .status()
        .expect("无法启动 Node 构建 SDK Runtime bridge");
    if !status.success() {
        panic!("SDK Runtime bridge 构建失败");
    }
    println!("cargo:rerun-if-changed=../sdk-runtime");
    println!("cargo:rerun-if-changed=../scripts/build-ai-sdk-runtime.mjs");
    println!("cargo:rerun-if-changed=../package.json");
    println!("cargo:rerun-if-changed=../package-lock.json");
    println!("cargo:rerun-if-changed=../node_modules/@henjicc/ai-sdk/package.json");
}

#[cfg(target_os = "macos")]
fn build_macos_native_bridge() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("macos/SayItMacBridge.m")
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
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rerun-if-changed=macos/SayItMacBridge.m");
}

/// sherpa-onnx-sys 与 transcribe-cpp（都是直接依赖且声明了 `links`，构建脚本先于本脚本运行）各自产出
/// 共享运行库：前者复制到当前 profile 的输出目录，后者经 `DEP_TRANSCRIBE_CPP_RUNTIME_DIR` 给出所在目录
/// （只有 Windows 以共享库加运行时后端模块的形态构建，macOS 静态链接，没有这个变量）。这里集中放到
/// `target/runtime-libs/`：打包配置引用的固定位置。tauri-build 在每个 profile 都会复制打包
/// 资源与 frameworks，配置若引用 `target/release`，dev、测试和 cargo check 都得先打过一次包。
/// Windows 测试程序旁边的 DLL 由 `scripts/run-rust-tests.mjs` 从这里复制过去。
fn distribute_runtime_libs() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let sherpa_names: &[&str] = match target_os.as_str() {
        "windows" => &WINDOWS_SHERPA_LIBS,
        "macos" => &MACOS_SHERPA_LIBS,
        "linux" => &LINUX_SHERPA_LIBS,
        _ => return,
    };
    let out_dir = std::env::var("OUT_DIR").expect("Cargo 缺少 OUT_DIR");
    let profile = std::env::var("PROFILE").expect("Cargo 缺少 PROFILE");
    let profile_dir = std::path::Path::new(&out_dir)
        .ancestors()
        .find(|path| path.file_name() == Some(std::ffi::OsStr::new(&profile)))
        .expect("无法从 OUT_DIR 定位 Cargo profile 输出目录");
    let manifest_dir = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("Cargo 缺少 CARGO_MANIFEST_DIR"),
    );
    // 启用 build.build-dir 或共享依赖缓存（如 huacnlee/cargo 的 shared-deps）时，
    // sherpa-onnx-sys 复制出的运行库可能位于同级 shared-deps/<profile> 或清单 target/<profile>。
    let shared_deps_profile_dir = profile_dir
        .parent()
        .and_then(|dir| dir.parent())
        .map(|root| root.join("shared-deps").join(&profile));
    let manifest_profile_dir = manifest_dir.join("target").join(&profile);
    let mut sources: Vec<std::path::PathBuf> = sherpa_names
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
    let runtime_dir = std::env::var_os("DEP_TRANSCRIBE_CPP_RUNTIME_DIR");
    if target_os == "windows" && runtime_dir.is_none() {
        panic!("transcribe-cpp 没有给出运行库目录；Windows 必须以 dynamic-backends 形态构建");
    }
    let mut transcribe_sources: Vec<std::path::PathBuf> = Vec::new();
    if let Some(runtime_dir) = runtime_dir {
        let entries = std::fs::read_dir(&runtime_dir).expect("无法读取 transcribe.cpp 运行库目录");
        transcribe_sources.extend(
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension() == Some(std::ffi::OsStr::new("dll"))),
        );
        sources.extend(transcribe_sources.iter().cloned());
    }
    // Windows 开发态（tauri dev / cargo run）的 say-it.exe 运行在 target/<profile> 下；
    // 当全局配置了 build.build-dir 时，OUT_DIR 对应的 profile_dir 与 manifest_dir/target/<profile>
    // 是两个目录，两处都需要同步最新 transcribe.dll 与 ggml*.dll，避免可执行文件加载到旧版本 DLL。
    if target_os == "windows" && !transcribe_sources.is_empty() {
        let transcribe_names: Vec<&std::ffi::OsStr> = transcribe_sources
            .iter()
            .map(|path| path.file_name().expect("运行库路径缺少文件名"))
            .collect();
        sync_transcribe_libs(&profile_dir, &transcribe_sources, &transcribe_names);
        if manifest_profile_dir != profile_dir {
            std::fs::create_dir_all(&manifest_profile_dir)
                .expect("无法创建 target/<profile> 运行库目录");
            sync_transcribe_libs(&manifest_profile_dir, &transcribe_sources, &transcribe_names);
        }
    }
    let names: Vec<&std::ffi::OsStr> = sources
        .iter()
        .map(|path| path.file_name().expect("运行库路径缺少文件名"))
        .collect();
    // 打包配置的路径相对 src-tauri 解析，所以固定写到清单目录下的 target，而不是实际 target 目录。
    let stage_dir = manifest_dir.join("target").join("runtime-libs");
    std::fs::create_dir_all(&stage_dir).expect("无法创建 target/runtime-libs");
    // Windows 打包资源按通配符取整个目录，从清单移除的旧库不能留在这里。
    for entry in std::fs::read_dir(&stage_dir)
        .expect("无法读取 target/runtime-libs")
        .flatten()
    {
        if !names.contains(&entry.file_name().as_os_str()) {
            std::fs::remove_file(entry.path())
                .unwrap_or_else(|error| panic!("无法删除 {}：{error}", entry.path().display()));
        }
    }
    for (source, name) in sources.iter().zip(&names) {
        if !source.is_file() {
            panic!("缺少运行库 {}，无法准备打包", source.display());
        }
        copy_if_changed(source, &stage_dir.join(name));
    }
}

fn sync_transcribe_libs(
    dest_dir: &std::path::Path,
    sources: &[std::path::PathBuf],
    names: &[&std::ffi::OsStr],
) {
    if let Ok(entries) = std::fs::read_dir(dest_dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name_lossy = file_name.to_string_lossy();
            let is_transcribe_dll = name_lossy.eq_ignore_ascii_case("transcribe.dll")
                || (name_lossy.to_ascii_lowercase().starts_with("ggml")
                    && name_lossy.to_ascii_lowercase().ends_with(".dll"));
            if is_transcribe_dll && !names.contains(&file_name.as_os_str()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    for (source, name) in sources.iter().zip(names) {
        if source.is_file() {
            copy_if_changed(source, &dest_dir.join(name));
        }
    }
}

// 内容未变时不重写：运行中的程序或并行的打包可能正占用目标文件。
fn copy_if_changed(source: &std::path::Path, dest: &std::path::Path) {
    let same = match (std::fs::metadata(source), std::fs::metadata(dest)) {
        (Ok(source), Ok(dest)) => {
            source.len() == dest.len() && source.modified().ok() == dest.modified().ok()
        }
        _ => false,
    };
    if !same {
        std::fs::copy(source, dest).unwrap_or_else(|error| {
            panic!(
                "复制 {} 到 {} 失败：{error}",
                source.display(),
                dest.display()
            )
        });
    }
}
