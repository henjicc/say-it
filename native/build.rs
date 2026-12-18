use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../shared/asr-models.json");
    println!("cargo:rerun-if-changed=../package-lock.json");
    if !matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows" | "macos")
    ) {
        return;
    }
    for file in [
        "rules.mjs",
        "sdk_meta.mjs",
        "../shared/builtin-punctuation-rule.json",
        "../shared/llm-recommended-models.json",
        "../ui/src/features/dictation/localRulesEngine.ts",
        "../ui/src/features/transcription/localOptimize.ts",
        "../ui/src/i18n/locales/zh/transcription.ts",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let meta = Command::new("node")
        .args(["--input-type=module", "-e", "import './rules.mjs'; import './sdk_meta.mjs';"])
        .output()
        .expect("需要 Node.js 生成规则、图标与参考价格");
    assert!(
        meta.status.success(),
        "生成本地规则和供应商元数据失败：{}",
        String::from_utf8_lossy(&meta.stderr)
    );
}
