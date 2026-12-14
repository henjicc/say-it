import { useCallback } from "react";
import { useLocaleStore } from "@/store/useLocaleStore";
import { toBcp47, type Locale, type LocalePreference } from "./locale";
import { MESSAGES, type MessageKey } from "./locales";

export type { Locale, LocalePreference } from "./locale";
export type { MessageKey } from "./locales";

export type MessageVars = Record<string, string | number | null | undefined>;

function interpolate(template: string, vars?: MessageVars): string {
  if (!vars) return template;
  // 跳过双花括号业务占位符（如 {{text}}、{{date}}），仅替换单花括号插值参数。
  return template.replace(/(?<!\{)\{([a-zA-Z0-9_]+)\}(?!\})/g, (match, name: string) => {
    const value = vars[name];
    return value === undefined || value === null ? match : String(value);
  });
}

export function getLocale(): Locale {
  return useLocaleStore.getState().locale;
}

export function tFor(locale: Locale, key: MessageKey, vars?: MessageVars): string {
  const table = MESSAGES[locale] ?? MESSAGES["zh-Hans"];
  const template = table[key] ?? MESSAGES["zh-Hans"][key] ?? key;
  return interpolate(template, vars);
}

/**
 * 通用翻译函数（可在 store、controller、纯工具函数及组件内调用）。
 * 在 React 组件中优先使用 `useT()` 以在语言切换时自动重渲染。
 */
export function t(key: MessageKey, vars?: MessageVars): string {
  return tFor(getLocale(), key, vars);
}

export function useT() {
  const locale = useLocaleStore((s) => s.locale);
  return useCallback((key: MessageKey, vars?: MessageVars) => tFor(locale, key, vars), [locale]);
}

export function useI18n() {
  const locale = useLocaleStore((s) => s.locale);
  const preference = useLocaleStore((s) => s.preference);
  const systemLocale = useLocaleStore((s) => s.systemLocale);
  const setPreference = useLocaleStore((s) => s.setPreference);
  const translate = useCallback((key: MessageKey, vars?: MessageVars) => tFor(locale, key, vars), [locale]);
  return {
    locale,
    preference,
    systemLocale,
    setPreference,
    t: translate,
    bcp47: toBcp47(locale),
  };
}

export function formatLocaleDateTime(date: Date, options?: Intl.DateTimeFormatOptions, locale: Locale = getLocale()): string {
  return date.toLocaleString(toBcp47(locale), options);
}

export function formatLocaleTime(date: Date, options?: Intl.DateTimeFormatOptions, locale: Locale = getLocale()): string {
  return date.toLocaleTimeString(toBcp47(locale), options);
}

export function formatLocaleNumber(value: number, options?: Intl.NumberFormatOptions, locale: Locale = getLocale()): string {
  return value.toLocaleString(toBcp47(locale), options);
}
