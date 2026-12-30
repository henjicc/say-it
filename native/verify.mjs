// Windows 离屏验收。先用 native/run.ps1 -BuildOnly 准备程序，再按改动指定场景。
// node native/verify.mjs --reference .local/tmp/reference dictation microphone audio navigate startup
import { execFileSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { parseArgs } from "node:util"
import { setPriority, constants } from "node:os"

const scenes = {
  dictation: ["simple", "dictation"],
  professional: ["pro", "dictation"],
  microphone: ["simple", "dictation", 0, "microphone"],
  rules: ["pro", "dictation", 4, "none", "light", "expanded"],
  audio: ["pro", "settings", 1, "meter", "dark"],
  settings: ["simple", "settings"],
  simpleaudio: ["simple", "settings", 1, "meter"],
  historysettings: ["simple", "settings", 0, "historysettings"],
  captions: ["simple", "captions"],
  live: ["simple", "captions", 1],
  bilingual: ["simple", "captions", 1, "en:bilingual"],
  traditional: ["simple", "captions", 1, "hant:bilingual"],
  timeline: ["pro", "captions", 5, "track"],
  transcript: ["simple", "transcript"],
  assistant: ["simple", "assistant"],
  translation: ["pro", "assistant", 3],
  models: ["pro", "models"],
  lexicon: ["pro", "lexicon"],
  history: ["pro", "history"],
  developer: ["pro", "developer"],
  narrow: ["narrow", "dictation"],
  navigate: ["simple", "settings", 0, "navigate"],
  switchtab: ["simple", "dictation", 1, "switchtab"],
  guideslide: ["simple", "settings", 0, "guideslide"],
  startup: ["simple", "dictation"],
}
const animated = new Set(["navigate", "switchtab", "guideslide"])
const { values, positionals } = parseArgs({ allowPositionals: true, options: {
  reference: { type: "string" },
  // 原版和原生版的字体栅格化不同，自动化回归阈值仅用于同环境的原生基准。
  strict: { type: "boolean" },
} })
if (!positionals.length || positionals.some(id => !Object.hasOwn(scenes, id)) ||
    (values.strict && !values.reference)) {
  throw new Error("指定要验收的场景，--strict 需要 --reference 目录。可选 " + Object.keys(scenes).join(" "))
}
if (process.platform !== "win32") throw new Error("需要 Windows 隐藏渲染后端")
setPriority(0, constants.priority.PRIORITY_BELOW_NORMAL)
const root = resolve(import.meta.dirname, "..")
const exe = join(import.meta.dirname, "target/debug/sayit-nsh.exe")
const tmp = join(root, ".local/tmp")
mkdirSync(tmp, { recursive: true })
const out = mkdtempSync(join(tmp, "nsh-verify-"))
const options = { windowsHide: true, cwd: root, timeout: 30000, maxBuffer: 64 * 1024 * 1024 }
const report = { scenes: {}, failures: [] }
console.log(out)

function pixels(file) {
  const data = execFileSync("magick", [file, "-alpha", "off", "-depth", "8", "ppm:-"], options)
  const header = /^P6\s+(\d+)\s+(\d+)\s+255\s/.exec(data.toString("ascii", 0, 80))
  if (!header) throw new Error("无法读取图像尺寸 " + file)
  const width = Number(header[1]), height = Number(header[2])
  const rgb = data.subarray(header[0].length)
  if (rgb.length !== width * height * 3) throw new Error("像素数不匹配 " + file)
  // 跳过标题栏和窗口边缘，排除仅窗口框架可见的空图。
  let low = 255, high = 0
  for (let y = Math.floor(height * 0.12); y < height * 0.94; y += 3) {
    for (let x = Math.floor(width * 0.05); x < width * 0.95; x += 3) {
      const value = rgb[(y * width + x) * 3 + 1]
      low = Math.min(low, value)
      high = Math.max(high, value)
    }
  }
  if (high - low < 40) throw new Error("主体无可辨认内容 " + file)
  return { width, height, rgb }
}

function diff(a, b, area = [0, 0, 1, 1], maskFile) {
  const { width: w, height: h } = a
  if (w !== b.width || h !== b.height) throw new Error(`基准尺寸 ${b.width}×${b.height}，实际 ${w}×${h}`)
  const [left, top, right, bottom] = area.map((v, i) => Math.floor(v * (i % 2 ? h : w)))
  const mask = maskFile && Buffer.alloc(w * h)
  let changed = 0
  for (let y = top; y < bottom; y++) {
    for (let x = left; x < right; x++) {
      const i = (y * w + x) * 3
      const d = Math.max(Math.abs(a.rgb[i] - b.rgb[i]), Math.abs(a.rgb[i+1] - b.rgb[i+1]),
        Math.abs(a.rgb[i+2] - b.rgb[i+2]))
      if (d > 20) {
        changed++
        if (mask) mask[y * w + x] = Math.max(80, d)
      }
    }
  }
  if (mask && changed) execFileSync("magick", ["-size", `${w}x${h}`, "-depth", "8", "gray:-", maskFile],
    { ...options, input: mask })
  return changed / ((right - left) * (bottom - top))
}

function capture(id, sample = 0, suffix = "") {
  const [mode, page, tab = 0, popup = "none", theme = "light", state = "default"] = scenes[id]
  const path = join(out, id + suffix + ".png")
  const args = ["--screenshot", path, mode, page, theme, String(tab), String(sample),
    state, "35", "idle", popup]
  if (id === "startup") args.push("--measure")
  const stdout = execFileSync(exe, args, options).toString("utf8")
  const frame = pixels(path)
  if (id === "startup") {
    const timing = stdout.split(/\r?\n/).filter(x => x.startsWith("NSH_METRIC "))
      .map(x => JSON.parse(x.slice("NSH_METRIC ".length)))
    if (timing.length !== 2) throw new Error("未收到两次首帧计时，请检查程序版本")
    return timing
  }
  return frame
}

function verify(id) {
  const result = report.scenes[id] = {}
  if (id === "startup") {
    result.runs = Array.from({length: 3}, (_, i) => capture(id, 0, "-" + i))
    return
  }
  if (animated.has(id)) {
    // 页面切换在 400ms 触发，320ms 仍可能是窗口已清空但新页面尚未挂载的空白帧。
    const [before, during, after] = [440, 625, 850].map(t => capture(id, t, "-" + t))
    // 避开试说演示的循环动画和标题栏。
    const body = id === "guideslide" ? [0.28, 0.22, 0.72, 0.76] : [0.03, 0.12, 0.38, 0.82]
    result.motion = [diff(before, during, body), diff(during, after, body), diff(before, after, body)]
    if (result.motion.some(v => v < 0.001)) throw new Error("未捕获可区分的起始、中间及结束画面")
    return
  }
  const frame = capture(id)
  result.size = [frame.width, frame.height]
  if (id === "microphone") {
    const closed = capture("dictation", 0, "-closed")
    // 浮层会遮盖右侧按钮。只比较未被遮挡的静音行名称和底部状态，避开浮层及其阴影。
    result.menu = diff(frame, closed, [0.14, 0.58, 0.37, 0.85])
    result.row = diff(frame, closed, [0.02, 0.55, 0.095, 0.66])
    result.footer = diff(frame, closed, [0.02, 0.89, 0.095, 0.99])
    if (result.menu < 0.005 || result.row > 0.001 || result.footer > 0.001) throw new Error("麦克风菜单未展开或改变底部布局")
  }
  const reference = values.reference && resolve(values.reference, id + ".png")
  if (!reference || !existsSync(reference)) {
    result.reference = "无对照图"
    if (values.reference) throw new Error(result.reference)
    return
  }
  const baseline = pixels(reference)
  result.reference = reference
  result.changed = diff(frame, baseline, undefined, join(out, id + "-diff.png"))
  if (values.strict && result.changed > 0.001) throw new Error("与同环境基准差异超过 0.1%")
}

for (const id of new Set(positionals)) {
  try {
    verify(id)
    const { reference, ...summary } = report.scenes[id]
    console.log(id, reference === "无对照图" ? reference : "", JSON.stringify(summary))
  } catch (e) {
    report.failures.push({ id, message: e.message })
    console.error(id, e.message)
    process.exitCode = 1
  }
  writeFileSync(join(out, "report.json"), JSON.stringify(report, null, 2))
}
