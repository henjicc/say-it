use std::{env, process::Command};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(sayit_nsh_native)");
    println!("cargo:rustc-cfg=sayit_nsh_native");
    println!("cargo:rerun-if-changed=../package-lock.json");
    for file in [
        "rules.mjs",
        "i18n.mjs",
        "i18n_extra.json",
        "../shared/builtin-punctuation-rule.json",
        "../ui/src/features/dictation/localRulesEngine.ts",
        "../ui/src/features/transcription/localOptimize.ts",
        "../ui/src/i18n/locales/index.ts",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    for locale in ["zh", "zh-Hant", "en"] {
        for ns in [
            "assistant",
            "common",
            "developer",
            "dictation",
            "models",
            "onboarding",
            "settings",
            "subtitles",
            "transcription",
        ] {
            println!("cargo:rerun-if-changed=../ui/src/i18n/locales/{locale}/{ns}.ts");
        }
    }
    let is_desktop = matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows" | "macos")
    );
    let script = if is_desktop {
        for file in [
            "sdk_meta.mjs",
            "../shared/asr-models.json",
            "../shared/llm-recommended-models.json",
        ] {
            println!("cargo:rerun-if-changed={file}");
        }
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
    #[cfg(target_os = "macos")]
    build_macos_native_bridge();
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
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rerun-if-changed=../src-tauri/macos/SayItMacBridge.m");
}
