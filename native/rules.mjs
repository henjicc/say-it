import {build} from "esbuild"
import {resolve} from "node:path"
import {writeFileSync} from "node:fs"

// 在构建期读取同一套内置规则、预设顺序和中文文案，不把 JS 引擎带入离线规则处理。
const {outputFiles} = await build({
  stdin: {
    resolveDir: process.cwd(),
    contents: `
      import {defaultLocalRules} from "@/features/dictation/localRulesEngine"
      import {SUBTITLE_LOCAL_PRESETS, resolveSubtitlePresetRules} from "@/features/transcription/localOptimize"
      export const defaults = defaultLocalRules()
      export const presets = SUBTITLE_LOCAL_PRESETS.map(({id,label,description})=>({
        id, label, description,
        rules: resolveSubtitlePresetRules(id,defaults).map(rule=>rule.id)
      }))
    `,
  },
  bundle:true, format:"esm", write:false,
  alias: {"~shared":resolve("../shared"), "@":resolve("../ui/src")},
  plugins:[{
    name:"native-rule-labels",
    setup(build){
      build.onResolve({filter:/^@\/i18n$/},()=>({path:"labels",namespace:"native"}))
      build.onLoad({filter:/.*/,namespace:"native"},()=>({
        resolveDir:process.cwd(),
        contents:`import {zhTranscription} from "@/i18n/locales/zh/transcription"
          export const t = key => zhTranscription[key]`,
      }))
    }
  }]
})
const data = await import("data:text/javascript;base64,"+Buffer.from(outputFiles[0].contents).toString("base64"))
writeFileSync(resolve(process.env.OUT_DIR, "rules.json"),JSON.stringify(data))
