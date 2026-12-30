fn main() {
    println!("cargo:rustc-check-cfg=cfg(sayit_sdk_host)");
    println!("cargo:rustc-cfg=sayit_sdk_host");
    println!("cargo:rustc-check-cfg=cfg(sayit_nsh_native)");
    build_sdk_runtime_bridge();
    #[cfg(target_os = "macos")]
    build_macos_browser_login_bridge();
}

#[cfg(target_os = "macos")]
fn build_macos_browser_login_bridge() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new()
        .file("macos/SayItBrowserLoginBridge.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .warnings(true)
        .compile("sayit_sdk_browser_login_bridge");
    for framework in ["AppKit", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rerun-if-changed=macos/SayItBrowserLoginBridge.m");
}

fn build_sdk_runtime_bridge() {
    let out_dir = std::env::var("OUT_DIR").expect("Cargo 缺少 OUT_DIR");
    let output = std::path::Path::new(&out_dir).join("sayit-ai-sdk-runtime");
    let status = std::process::Command::new("node")
        .arg("../../../scripts/build-ai-sdk-runtime.mjs")
        .arg(&output)
        .status()
        .expect("无法启动 Node 构建 SDK Runtime bridge");
    if !status.success() {
        panic!("SDK Runtime bridge 构建失败");
    }
    println!("cargo:rerun-if-changed=../../../sdk-runtime");
    println!("cargo:rerun-if-changed=../../../scripts/build-ai-sdk-runtime.mjs");
    println!("cargo:rerun-if-changed=../../../package.json");
    println!("cargo:rerun-if-changed=../../../package-lock.json");
    println!("cargo:rerun-if-changed=../../../node_modules/@henjicc/ai-sdk/package.json");
}
