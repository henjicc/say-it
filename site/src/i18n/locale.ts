import type { Locale } from "./messages";

const LOCALE_STORAGE_KEY = "sayitSiteLocale";

export function parseLocaleTag(value: string | null | undefined): Locale | null {
  if (!value) return null;
  const normalized = value.trim().toLowerCase();
  if (normalized === "zh" || normalized.startsWith("zh-") || normalized.startsWith("zh_")) {
    return "zh";
  }
  if (normalized === "en" || normalized.startsWith("en-") || normalized.startsWith("en_")) {
    return "en";
  }
  return null;
}

/**
 * 解析官网初始语言，优先级：URL `?lang=` > 本地手动偏好 > 浏览器首选语言。
 * 浏览器语言不含中文/英文时（如日文、德文等国际访客）默认展示英文。
 */
export function resolveInitialLocale(input: {
  search?: string;
  stored?: string | null;
  languages?: readonly string[];
}): Locale {
  if (input.search) {
    const queryLocale = parseLocaleTag(new URLSearchParams(input.search).get("lang"));
    if (queryLocale) return queryLocale;
  }

  const storedLocale = parseLocaleTag(input.stored);
  if (storedLocale) return storedLocale;

  const languages = input.languages?.filter(Boolean) ?? [];
  if (languages.length > 0) {
    for (const lang of languages) {
      const matched = parseLocaleTag(lang);
      if (matched) return matched;
    }
    return "en";
  }

  return "zh";
}

export function readInitialLocale(): Locale {
  let stored: string | null = null;
  try {
    stored = window.localStorage.getItem(LOCALE_STORAGE_KEY);
  } catch {
    // 忽略受限存储
  }

  const languages =
    navigator.languages && navigator.languages.length > 0
      ? navigator.languages
      : navigator.language
        ? [navigator.language]
        : [];

  return resolveInitialLocale({
    search: window.location.search,
    stored,
    languages,
  });
}

/**
 * 仅在用户主动切换语言时持久化偏好，并移除地址栏里的 `lang` 参数，
 * 避免刷新后旧 URL 参数覆盖新的手动选择。
 */
export function persistLocaleChoice(locale: Locale): void {
  try {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // 忽略受限存储
  }

  try {
    const url = new URL(window.location.href);
    if (url.searchParams.has("lang")) {
      url.searchParams.delete("lang");
      const nextUrl = `${url.pathname}${url.search}${url.hash}`;
      window.history.replaceState(window.history.state, "", nextUrl);
    }
  } catch {
    // 忽略非标准地址环境
  }
}
