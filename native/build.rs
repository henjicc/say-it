use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../shared/asr-models.json");
    println!("cargo:rerun-if-changed=../package-lock.json");
    if !matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("windows" | "macos")
    ) {
        return;
    }
    for file in ["rules.mjs","../shared/builtin-punctuation-rule.json","../ui/src/features/dictation/localRulesEngine.ts","../ui/src/features/transcription/localOptimize.ts","../ui/src/i18n/locales/zh/transcription.ts"]{
        println!("cargo:rerun-if-changed={file}");
    }
    let icons=Command::new("node").args(["--input-type=module","-e",r#"
        import './rules.mjs'
        import {VOLCENGINE_MT_LANGUAGES} from '@henjicc/ai-sdk/capabilities/translation/volcengine'
        import {readFileSync,writeFileSync} from 'node:fs'
        import {findProviderIcon,renderBrandIconSvg} from '@henjicc/ai-sdk/icons'
        const models=JSON.parse(readFileSync('../shared/asr-models.json','utf8'))
        const icons={}
        for(const {providerId:id,sdkCapabilitySource} of models){
          if(!sdkCapabilitySource || icons[id])continue
          const key=id==='llm-gemini'?'google-ai-studio':id.replace(/^llm-/, '')
          const asset=findProviderIcon(key)
          if(asset) icons[id]=['light','dark'].map(theme=>renderBrandIconSvg(asset,{theme,variant:'color',idPrefix:'asr'}))
        }
        writeFileSync(process.env.OUT_DIR + '/volcengine-languages.json',JSON.stringify(VOLCENGINE_MT_LANGUAGES))
        process.stdout.write(JSON.stringify(icons))
    "#]).output().expect("需要 Node.js 生成供应商图标");
    assert!(
        icons.status.success(),
        "生成本地规则和供应商图标失败：{}",
        String::from_utf8_lossy(&icons.stderr)
    );
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("providers.json"),
        icons.stdout,
    )
    .expect("无法写入供应商图标");
}
