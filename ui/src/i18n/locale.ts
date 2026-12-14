export type LocalePreference = "system" | "zh" | "en";
export type Locale = "zh" | "en";

export function parseLocalePreference(value: unknown): LocalePreference {
  if (typeof value !== "string") return "system";
  const normalized = value.trim().toLowerCase();
  if (normalized === "zh" || normalized === "zh-cn" || normalized === "zh-hans") return "zh";
  if (normalized === "en" || normalized === "en-us") return "en";
  return "system";
}

export function parseResolvedLocale(value: unknown): Locale | null {
  if (typeof value !== "string") return null;
  const normalized = value.trim().toLowerCase();
  if (normalized === "zh" || normalized.startsWith("zh-") || normalized.startsWith("zh_")) return "zh";
  if (normalized === "en" || normalized.startsWith("en-") || normalized.startsWith("en_")) return "en";
  return null;
}

/**
 * 将任意系统语言标签解析为界面语言：
 * 仅主语言子标签为 `zh`（涵盖简体中文与繁体中文：zh / zh-CN / zh-SG / zh-TW / zh-HK / zh-MO / zh-Hans / zh-Hant）时返回 `"zh"`，
 * 其余所有非中文语言统一返回 `"en"`。
 */
export function localeFromLanguageTag(tag: string | null | undefined): Locale {
  if (!tag) return "en";
  const trimmed = tag.trim();
  if (!trimmed) return "en";
  const primary = trimmed.split(/[-_.@]/)[0]?.toLowerCase() ?? "";
  return primary === "zh" ? "zh" : "en";
}

export function detectBrowserSystemLocale(languages?: readonly string[]): Locale {
  const candidates =
    languages ??
    (typeof navigator !== "undefined"
      ? navigator.languages && navigator.languages.length > 0
        ? navigator.languages
        : navigator.language
          ? [navigator.language]
          : []
      : []);
  const primary = candidates.find((item) => typeof item === "string" && item.trim().length > 0);
  return localeFromLanguageTag(primary);
}

export function resolveLocale(preference: LocalePreference, systemLocale: Locale): Locale {
  if (preference === "zh") return "zh";
  if (preference === "en") return "en";
  return systemLocale;
}

export function toBcp47(locale: Locale): string {
  return locale === "zh" ? "zh-CN" : "en-US";
}

export function toHtmlLang(locale: Locale): string {
  return locale === "zh" ? "zh-CN" : "en";
}
