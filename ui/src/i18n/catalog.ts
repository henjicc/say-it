import { getLocale, type Locale } from "./index";

/**
 * 内置供应商、模型与远程官方目录的本地化显示名称映射。
 * 保持后端持久化 ID 与已签名 .sayit 模型包清单不变，界面层按当前语言动态呈现。
 */

const BUILTIN_PROVIDER_NAMES: Record<string, { zh: string; en: string }> = {
  bailian: { zh: "阿里云百炼", en: "Alibaba DashScope" },
  volcengine: { zh: "火山引擎", en: "Volcengine" },
  siliconflow: { zh: "硅基流动", en: "SiliconFlow" },
  "llm-groq": { zh: "Groq", en: "Groq" },
  "system-ocr": { zh: "macOS 系统 OCR", en: "macOS System OCR" },
  "local-ppocr": { zh: "内置 PP-OCRv6 Tiny", en: "Built-in PP-OCRv6 Tiny" },
  "apple-speech": { zh: "Apple 系统本地识别", en: "Apple On-Device Speech" },
  "local-qwen3-asr-0.6b": { zh: "本地 Qwen3-ASR-0.6B", en: "Local Qwen3-ASR-0.6B" },
  "local-qwen3-asr-1.7b": { zh: "本地 Qwen3-ASR-1.7B", en: "Local Qwen3-ASR-1.7B" },
  "local-cohere-transcribe-03-2026": { zh: "本地 Cohere Transcribe", en: "Local Cohere Transcribe" },
  "local-fun-asr-nano": { zh: "本地 Fun-ASR-Nano", en: "Local Fun-ASR-Nano" },
  "local-sensevoice-small": { zh: "本地 SenseVoice Small", en: "Local SenseVoice Small" },
  "local-paraformer-zh": { zh: "本地 Paraformer 中文", en: "Local Paraformer ZH" },
  "local-fire-red-asr-2": { zh: "本地 FireRedASR-2", en: "Local FireRedASR-2" },
  "local-sayit-polish-1.7b": { zh: "本地 SayIt-Polish 1.7B", en: "Local SayIt-Polish 1.7B" },
  "local-sayit-polish-4b": { zh: "本地 SayIt-Polish 4B", en: "Local SayIt-Polish 4B" },
  "local-sayit-polish-9b": { zh: "本地 SayIt-Polish 9B", en: "Local SayIt-Polish 9B" },
  "local-punctuation": { zh: "本地标点", en: "Local Punctuation" },
  "local-vad": { zh: "本地 VAD 语音检测", en: "Local VAD" },
};

const PROVIDER_CONFIG_FIELD_LABELS: Record<string, { zh: string; en: string }> = {
  apiKey: { zh: "API Key", en: "API Key" },
  arkApiKey: { zh: "方舟 API Key", en: "Ark API Key" },
  model: { zh: "模型", en: "Model" },
  baseUrl: { zh: "接口地址", en: "Base URL" },
};

const BUILTIN_MODEL_LABELS: Record<string, { zh: string; en: string }> = {
  "apple-speech-transcriber-live": { zh: "Apple 系统本地识别", en: "Apple On-Device Speech" },
  "local-ppocr-v6-tiny": { zh: "PP-OCRv6 Tiny（内置）", en: "PP-OCRv6 Tiny (Built-in)" },
  "system-ocr": { zh: "macOS 系统 OCR", en: "macOS System OCR" },
};

export function localizeProviderName(id: string, fallback: string, locale: Locale = getLocale()): string {
  const mapped = BUILTIN_PROVIDER_NAMES[id];
  if (mapped) return mapped[locale];
  if (locale === "en") {
    if (fallback.startsWith("本地 ")) {
      return `Local ${fallback.slice(3)}`;
    }
    if (fallback === "阿里云百炼") return "Alibaba DashScope";
    if (fallback === "火山引擎") return "Volcengine";
    if (fallback === "硅基流动") return "SiliconFlow";
  }
  return fallback;
}

export function localizeProviderFieldLabel(
  providerId: string,
  fieldKey: string,
  fallback: string,
  locale: Locale = getLocale(),
): string {
  if (locale === "zh") return fallback;
  if (providerId === "volcengine" && fieldKey === "apiKey" && fallback === "语音 API Key") {
    return "Speech API Key";
  }
  const mapped = PROVIDER_CONFIG_FIELD_LABELS[fieldKey];
  if (mapped) return mapped.en;
  if (fallback === "语音 API Key") return "Speech API Key";
  if (fallback === "方舟 API Key") return "Ark API Key";
  if (fallback === "模型") return "Model";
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
  return fallback;
}

const SCENE_LABELS: Record<string, { zh: string; en: string }> = {
  "AI 对话": { zh: "AI 对话", en: "AI Chat" },
  "终端": { zh: "终端", en: "Terminal" },
  "代码编辑器": { zh: "代码编辑器", en: "Code Editor" },
  "聊天": { zh: "聊天", en: "Messaging" },
  "写作": { zh: "写作", en: "Writing" },
  "浏览器": { zh: "浏览器", en: "Browser" },
  "通用": { zh: "通用", en: "General" },
};

export function localizeSceneName(scene: string, locale: Locale = getLocale()): string {
  return SCENE_LABELS[scene]?.[locale] ?? scene;
}

const SCENE_APP_LABELS: Record<string, { zh: string; en: string }> = {
  wechat: { zh: "微信", en: "WeChat" },
  weixin: { zh: "微信", en: "WeChat" },
  wxwork: { zh: "企业微信", en: "WeCom" },
  qq: { zh: "QQ", en: "QQ" },
  dingtalk: { zh: "钉钉", en: "DingTalk" },
  feishu: { zh: "飞书", en: "Feishu / Lark" },
  lark: { zh: "飞书", en: "Lark" },
  cmd: { zh: "命令提示符", en: "Command Prompt" },
  terminal: { zh: "终端", en: "Terminal" },
  mail: { zh: "邮件", en: "Mail" },
  notes: { zh: "备忘录", en: "Notes" },
  wps: { zh: "WPS", en: "WPS Office" },
  "360se": { zh: "360 浏览器", en: "360 Browser" },
  "360chrome": { zh: "360 极速浏览器", en: "360 Chrome" },
};

export function localizeSceneAppLabel(key: string, fallback: string, locale: Locale = getLocale()): string {
  const mapped = SCENE_APP_LABELS[key.toLowerCase()];
  if (mapped) return mapped[locale];
  return fallback;
}
