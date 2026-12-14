import { API_KEY_URLS_BY_ADAPTER } from "@/features/settings/apiKeyLinks";
import { t } from "@/i18n";

/**
 * 可添加的大模型服务。阿里云百炼、火山引擎（方舟）与 Groq 已内置且包含大模型，不在这里出现。
 * 有推荐模型目录的供应商以目录第一项为默认模型，没有目录的才在这里写默认模型。
 */
export const LLM_PROVIDER_PRESETS = [
  { adapter: "openai", name: "OpenAI", model: "gpt-4o-mini", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.openai },
  { adapter: "anthropic", name: "Anthropic", model: "claude-haiku-5-5", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.anthropic },
  { adapter: "gemini", name: "Google Gemini", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.gemini },
  { adapter: "kimi", name: "Kimi", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.kimi },
  { adapter: "bigmodel", get name() { return t("models.preset.bigmodel"); }, apiKeyUrl: API_KEY_URLS_BY_ADAPTER.bigmodel },
  { adapter: "deepseek", name: "DeepSeek", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.deepseek },
  { adapter: "mimo", get name() { return t("models.preset.mimo"); }, apiKeyUrl: API_KEY_URLS_BY_ADAPTER.mimo },
  { adapter: "minimax", name: "MiniMax", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.minimax },
  { adapter: "ppio", get name() { return t("models.preset.ppio"); }, apiKeyUrl: API_KEY_URLS_BY_ADAPTER.ppio },
  { adapter: "open_router", name: "OpenRouter", apiKeyUrl: API_KEY_URLS_BY_ADAPTER.open_router },
  { adapter: "custom", get name() { return t("models.preset.custom"); }, apiKeyUrl: null },
] as const;
