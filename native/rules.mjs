import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// 直接从 shared/builtin-rules.json 读取内置规则与字幕预设，零前端目录与 esbuild 依赖。
const raw = readFileSync(resolve("../shared/builtin-rules.json"), "utf8");
const parsed = JSON.parse(raw);
if (!Array.isArray(parsed.defaults) || !Array.isArray(parsed.presets)) {
  throw new Error("shared/builtin-rules.json 缺少有效的 defaults 或 presets 数组");
}
writeFileSync(resolve(process.env.OUT_DIR, "rules.json"), JSON.stringify(parsed));
