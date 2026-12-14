export type LocalePreference = "system" | "zh-Hans" | "zh-Hant" | "en";
export type Locale = "zh-Hans" | "zh-Hant" | "en";

export function parseLocalePreference(value: unknown): LocalePreference {
  if (typeof value !== "string") return "system";
  const normalized = value.trim().toLowerCase();
  if (normalized === "system") return "system";
  if (
    normalized === "zh"
    || normalized === "zh-cn"
    || normalized === "zh-sg"
    || normalized === "zh-hans"
    || normalized === "zh-hans-cn"
    || normalized === "zh-hans-sg"
  ) {
    return "zh-Hans";
  }
  if (
    normalized === "zh-hant"
    || normalized === "zh-tw"
    || normalized === "zh-hk"
    || normalized === "zh-mo"
    || normalized === "zh-hant-tw"
    || normalized === "zh-hant-hk"
    || normalized === "zh-hant-mo"
  ) {
    return "zh-Hant";
  }
  if (normalized === "en" || normalized === "en-us" || normalized === "en-gb") {
    return "en";
  }
  return "system";
}

export function parseResolvedLocale(value: unknown): Locale | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const pref = parseLocalePreference(trimmed);
  if (pref !== "system") return pref;
  return null;
}

/**
 * 将任意 BCP-47 / POSIX 系统语言标签解析为界面语言：
 * - `zh-Hant*` / `zh-TW*` / `zh-HK*` / `zh-MO*` → `"zh-Hant"`（繁體中文）
 * - 其余 `zh*`（`zh` / `zh-CN` / `zh-SG` / `zh-Hans*`）→ `"zh-Hans"`（简体中文）
 * - 其余所有非中文语言 → `"en"`（English）
 */
export function localeFromLanguageTag(tag: string | null | undefined): Locale {
  if (!tag) return "en";
  const trimmed = tag.trim();
  if (!trimmed) return "en";
  const clean = trimmed.split(/[.@]/)[0] ?? "";
  const parts = clean.split(/[-_]/).filter(Boolean);
  const primary = parts[0]?.toLowerCase() ?? "";
  if (primary !== "zh") return "en";
  for (let i = 1; i < parts.length; i += 1) {
    const sub = parts[i].toLowerCase();
    if (sub === "hant" || sub === "tw" || sub === "hk" || sub === "mo") return "zh-Hant";
    if (sub === "hans" || sub === "cn" || sub === "sg") return "zh-Hans";
  }
  return "zh-Hans";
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
  if (preference === "zh-Hans") return "zh-Hans";
  if (preference === "zh-Hant") return "zh-Hant";
  if (preference === "en") return "en";
  return systemLocale;
}

export function toBcp47(locale: Locale): string {
  if (locale === "zh-Hans") return "zh-CN";
  if (locale === "zh-Hant") return "zh-TW";
  return "en-US";
}

export function toHtmlLang(locale: Locale): string {
  if (locale === "zh-Hans") return "zh-CN";
  if (locale === "zh-Hant") return "zh-Hant";
  return "en";
}
