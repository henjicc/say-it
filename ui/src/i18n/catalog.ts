import { getLocale, type Locale } from "./index";

/**
 * 内置供应商、模型与远程官方目录的本地化显示名称映射。
 * 保持后端持久化 ID 与已签名 .sayit 模型包清单不变，界面层按当前语言动态呈现。
 */

type LocalizedTriple = Record<Locale, string>;

const BUILTIN_PROVIDER_NAMES: Record<string, LocalizedTriple> = {
  bailian: { "zh-Hans": "阿里云百炼", "zh-Hant": "阿里雲百煉", en: "Alibaba DashScope" },
  volcengine: { "zh-Hans": "火山引擎", "zh-Hant": "火山引擎", en: "Volcengine" },
  siliconflow: { "zh-Hans": "硅基流动", "zh-Hant": "矽基流動", en: "SiliconFlow" },
  "llm-groq": { "zh-Hans": "Groq", "zh-Hant": "Groq", en: "Groq" },
  "system-ocr": { "zh-Hans": "macOS 系统 OCR", "zh-Hant": "macOS 系統 OCR", en: "macOS System OCR" },
  "local-ppocr": { "zh-Hans": "内置 PP-OCRv6 Tiny", "zh-Hant": "內建 PP-OCRv6 Tiny", en: "Built-in PP-OCRv6 Tiny" },
  "apple-speech": { "zh-Hans": "Apple 系统本地识别", "zh-Hant": "Apple 系統本機辨識", en: "Apple On-Device Speech" },
  "local-qwen3-asr-0.6b": { "zh-Hans": "本地 Qwen3-ASR-0.6B", "zh-Hant": "本機 Qwen3-ASR-0.6B", en: "Local Qwen3-ASR-0.6B" },
  "local-qwen3-asr-1.7b": { "zh-Hans": "本地 Qwen3-ASR-1.7B", "zh-Hant": "本機 Qwen3-ASR-1.7B", en: "Local Qwen3-ASR-1.7B" },
  "local-cohere-transcribe-03-2026": { "zh-Hans": "本地 Cohere Transcribe", "zh-Hant": "本機 Cohere Transcribe", en: "Local Cohere Transcribe" },
  "local-fun-asr-nano": { "zh-Hans": "本地 Fun-ASR-Nano", "zh-Hant": "本機 Fun-ASR-Nano", en: "Local Fun-ASR-Nano" },
  "local-sensevoice-small": { "zh-Hans": "本地 SenseVoice Small", "zh-Hant": "本機 SenseVoice Small", en: "Local SenseVoice Small" },
  "local-paraformer-zh": { "zh-Hans": "本地 Paraformer 中文", "zh-Hant": "本機 Paraformer 中文", en: "Local Paraformer ZH" },
  "local-fire-red-asr-2": { "zh-Hans": "本地 FireRedASR-2", "zh-Hant": "本機 FireRedASR-2", en: "Local FireRedASR-2" },
  "local-sayit-polish-1.7b": { "zh-Hans": "本地 SayIt-Polish 1.7B", "zh-Hant": "本機 SayIt-Polish 1.7B", en: "Local SayIt-Polish 1.7B" },
  "local-sayit-polish-4b": { "zh-Hans": "本地 SayIt-Polish 4B", "zh-Hant": "本機 SayIt-Polish 4B", en: "Local SayIt-Polish 4B" },
  "local-sayit-polish-9b": { "zh-Hans": "本地 SayIt-Polish 9B", "zh-Hant": "本機 SayIt-Polish 9B", en: "Local SayIt-Polish 9B" },
  "local-punctuation": { "zh-Hans": "本地标点", "zh-Hant": "本機標點", en: "Local Punctuation" },
  "local-vad": { "zh-Hans": "本地 VAD 语音检测", "zh-Hant": "本機 VAD 語音偵測", en: "Local VAD" },
};

const PROVIDER_CONFIG_FIELD_LABELS: Record<string, LocalizedTriple> = {
  apiKey: { "zh-Hans": "API Key", "zh-Hant": "API Key", en: "API Key" },
  arkApiKey: { "zh-Hans": "方舟 API Key", "zh-Hant": "方舟 API Key", en: "Ark API Key" },
  model: { "zh-Hans": "模型", "zh-Hant": "模型", en: "Model" },
  baseUrl: { "zh-Hans": "接口地址", "zh-Hant": "API 位址", en: "Base URL" },
  workspaceId: { "zh-Hans": "业务空间 ID（可选）", "zh-Hant": "業務空間 ID（可選）", en: "Workspace ID (Optional)" },
};

const BUILTIN_MODEL_LABELS: Record<string, LocalizedTriple> = {
  "apple-speech-transcriber-live": { "zh-Hans": "Apple 系统本地识别", "zh-Hant": "Apple 系統本機辨識", en: "Apple On-Device Speech" },
  "local-ppocr-v6-tiny": { "zh-Hans": "PP-OCRv6 Tiny（内置）", "zh-Hant": "PP-OCRv6 Tiny（內建）", en: "PP-OCRv6 Tiny (Built-in)" },
  "system-ocr": { "zh-Hans": "macOS 系统 OCR", "zh-Hant": "macOS 系統 OCR", en: "macOS System OCR" },
};

export function localizeProviderName(id: string, fallback: string, locale: Locale = getLocale()): string {
  const mapped = BUILTIN_PROVIDER_NAMES[id];
  if (mapped) return mapped[locale];
  if (locale === "en") {
    if (fallback.startsWith("本地 ")) return `Local ${fallback.slice(3)}`;
    if (fallback === "阿里云百炼") return "Alibaba DashScope";
    if (fallback === "火山引擎") return "Volcengine";
    if (fallback === "硅基流动") return "SiliconFlow";
  } else if (locale === "zh-Hant") {
    if (fallback.startsWith("本地 ")) return `本機 ${fallback.slice(3)}`;
    if (fallback === "阿里云百炼") return "阿里雲百煉";
    if (fallback === "硅基流动") return "矽基流動";
  }
  return fallback;
}

export function localizeProviderFieldLabel(
  providerId: string,
  fieldKey: string,
  fallback: string,
  locale: Locale = getLocale(),
): string {
  if (locale === "zh-Hans") return fallback;
  if (providerId === "volcengine" && fieldKey === "apiKey" && fallback === "语音 API Key") {
    return locale === "zh-Hant" ? "語音 API Key" : "Speech API Key";
  }
  const mapped = PROVIDER_CONFIG_FIELD_LABELS[fieldKey];
  if (mapped) return mapped[locale];
  if (fallback === "语音 API Key") return locale === "zh-Hant" ? "語音 API Key" : "Speech API Key";
  if (fallback === "方舟 API Key") return locale === "zh-Hant" ? "方舟 API Key" : "Ark API Key";
  if (fallback === "模型") return locale === "zh-Hant" ? "模型" : "Model";
  return fallback;
}

export function localizeModelLabel(id: string, fallback: string, locale: Locale = getLocale()): string {
  const mapped = BUILTIN_MODEL_LABELS[id];
  if (mapped) return mapped[locale];
  if (locale === "en") {
    return fallback
      .replace(/（内置）/g, " (Built-in)")
      .replace(/（轻量）/g, " (Light)")
      .replace(/（均衡）/g, " (Balanced)")
      .replace(/（旗舰）/g, " (Pro)")
      .replace(/（实时）/g, " (Realtime)")
      .replace(/（非实时）/g, " (Offline)")
      .replace(/\s*整句$/, " Sentence")
      .replace(/\s*文件识别$/, " File ASR")
      .replace(/^本地\s*/, "Local ");
  }
  if (locale === "zh-Hant") {
    return fallback
      .replace(/（内置）/g, "（內建）")
      .replace(/（轻量）/g, "（輕量）")
      .replace(/（均衡）/g, "（均衡）")
      .replace(/（旗舰）/g, "（旗艦）")
      .replace(/（实时）/g, "（即時）")
      .replace(/（非实时）/g, "（非即時）")
      .replace(/\s*文件识别$/, " 檔案辨識")
      .replace(/^本地\s*/, "本機 ");
  }
  return fallback;
}

const SCENE_LABELS: Record<string, LocalizedTriple> = {
  "AI 对话": { "zh-Hans": "AI 对话", "zh-Hant": "AI 對話", en: "AI Chat" },
  "终端": { "zh-Hans": "终端", "zh-Hant": "終端機", en: "Terminal" },
  "代码编辑器": { "zh-Hans": "代码编辑器", "zh-Hant": "程式碼編輯器", en: "Code Editor" },
  "聊天": { "zh-Hans": "聊天", "zh-Hant": "即時通訊", en: "Messaging" },
  "写作": { "zh-Hans": "写作", "zh-Hant": "寫作", en: "Writing" },
  "浏览器": { "zh-Hans": "浏览器", "zh-Hant": "瀏覽器", en: "Browser" },
  "通用": { "zh-Hans": "通用", "zh-Hant": "通用", en: "General" },
};

export function localizeSceneName(scene: string, locale: Locale = getLocale()): string {
  return SCENE_LABELS[scene]?.[locale] ?? scene;
}

const SCENE_APP_LABELS: Record<string, LocalizedTriple> = {
  wechat: { "zh-Hans": "微信", "zh-Hant": "WeChat", en: "WeChat" },
  weixin: { "zh-Hans": "微信", "zh-Hant": "WeChat", en: "WeChat" },
  wxwork: { "zh-Hans": "企业微信", "zh-Hant": "企業微信", en: "WeCom" },
  qq: { "zh-Hans": "QQ", "zh-Hant": "QQ", en: "QQ" },
  dingtalk: { "zh-Hans": "钉钉", "zh-Hant": "釘釘", en: "DingTalk" },
  feishu: { "zh-Hans": "飞书", "zh-Hant": "飛書 / Lark", en: "Feishu / Lark" },
  lark: { "zh-Hans": "飞书", "zh-Hant": "Lark", en: "Lark" },
  cmd: { "zh-Hans": "命令提示符", "zh-Hant": "命令提示字元", en: "Command Prompt" },
  terminal: { "zh-Hans": "终端", "zh-Hant": "終端機", en: "Terminal" },
  mail: { "zh-Hans": "邮件", "zh-Hant": "郵件", en: "Mail" },
  notes: { "zh-Hans": "备忘录", "zh-Hant": "備忘錄", en: "Notes" },
  wps: { "zh-Hans": "WPS", "zh-Hant": "WPS Office", en: "WPS Office" },
  "360se": { "zh-Hans": "360 浏览器", "zh-Hant": "360 瀏覽器", en: "360 Browser" },
  "360chrome": { "zh-Hans": "360 极速浏览器", "zh-Hant": "360 極速瀏覽器", en: "360 Chrome" },
};

export function localizeSceneAppLabel(key: string, fallback: string, locale: Locale = getLocale()): string {
  const mapped = SCENE_APP_LABELS[key.toLowerCase()];
  if (mapped) return mapped[locale];
  return fallback;
}
