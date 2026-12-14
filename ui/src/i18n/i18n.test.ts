import { describe, expect, it, beforeEach } from "vitest";
import {
  detectBrowserSystemLocale,
  localeFromLanguageTag,
  parseLocalePreference,
  resolveLocale,
} from "./locale";
import { enMessages, zhMessages, type MessageKey } from "./locales";
import { zhCommon } from "./locales/zh/common";
import { zhSettings } from "./locales/zh/settings";
import { zhDictation } from "./locales/zh/dictation";
import { zhSubtitles } from "./locales/zh/subtitles";
import { zhTranscription } from "./locales/zh/transcription";
import { zhAssistant } from "./locales/zh/assistant";
import { zhModels } from "./locales/zh/models";
import { zhOnboarding } from "./locales/zh/onboarding";
import { zhDeveloper } from "./locales/zh/developer";
import { t, tFor } from "./index";
import {
  localizeModelLabel,
  localizeProviderFieldLabel,
  localizeProviderName,
  localizeSceneName,
} from "./catalog";
import { applyLiveLocaleChange, hydrateLocale, useLocaleStore } from "@/store/useLocaleStore";

function extractPlaceholders(template: string): string[] {
  // 忽略业务模板里的双花括号变量（如 {{date}}、{{text}}），只校验单花括号插值参数。
  const withoutDoubleBraces = template.replace(/\{\{[a-zA-Z0-9_]+\}\}/g, "");
  return Array.from(new Set([...withoutDoubleBraces.matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((m) => m[1]))).sort();
}

describe("i18n locale resolution", () => {
  it("resolves all Simplified and Traditional Chinese tags to zh", () => {
    for (const tag of [
      "zh",
      "ZH",
      "zh-CN",
      "zh_CN",
      "zh-Hans",
      "zh-Hans-CN",
      "zh-SG",
      "zh-TW",
      "zh_TW",
      "zh-HK",
      "zh-MO",
      "zh-Hant",
      "zh-Hant-TW",
      "zh-Hant-HK",
    ]) {
      expect(localeFromLanguageTag(tag), `tag=${tag}`).toBe("zh");
    }
  });

  it("resolves all non-Chinese tags to en", () => {
    for (const tag of ["en", "en-US", "en-GB", "ja", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES", "", null, undefined]) {
      expect(localeFromLanguageTag(tag), `tag=${String(tag)}`).toBe("en");
    }
  });

  it("detects system locale from primary preferred language", () => {
    expect(detectBrowserSystemLocale(["zh-TW", "en-US"])).toBe("zh");
    expect(detectBrowserSystemLocale(["zh-HK"])).toBe("zh");
    expect(detectBrowserSystemLocale(["en-US", "zh-CN"])).toBe("en");
    expect(detectBrowserSystemLocale(["ja-JP", "zh-CN"])).toBe("en");
    expect(detectBrowserSystemLocale([])).toBe("en");
  });

  it("defaults preference to system and honors explicit overrides", () => {
    expect(parseLocalePreference(undefined)).toBe("system");
    expect(parseLocalePreference("")).toBe("system");
    expect(parseLocalePreference("fr")).toBe("system");
    expect(parseLocalePreference("zh")).toBe("zh");
    expect(parseLocalePreference("en")).toBe("en");

    expect(resolveLocale("system", "zh")).toBe("zh");
    expect(resolveLocale("system", "en")).toBe("en");
    expect(resolveLocale("zh", "en")).toBe("zh");
    expect(resolveLocale("en", "zh")).toBe("en");
  });
});

describe("i18n dictionaries integrity", () => {
  it("has no duplicate keys across domain namespaces", () => {
    const domains = [
      zhCommon,
      zhSettings,
      zhDictation,
      zhSubtitles,
      zhTranscription,
      zhAssistant,
      zhModels,
      zhOnboarding,
      zhDeveloper,
    ];
    const seen = new Set<string>();
    const duplicates: string[] = [];
    for (const domain of domains) {
      for (const key of Object.keys(domain)) {
        if (seen.has(key)) duplicates.push(key);
        seen.add(key);
      }
    }
    expect(duplicates).toEqual([]);
  });

  it("keeps zh and en keys, non-empty values, and interpolation placeholders in sync", () => {
    const zhKeys = Object.keys(zhMessages) as MessageKey[];
    const enKeys = Object.keys(enMessages) as MessageKey[];
    expect(enKeys.sort()).toEqual([...zhKeys].sort());

    const ALLOW_EMPTY_IN_ONE_LOCALE = new Set<MessageKey>(["onboarding.demo.polish.text4"]);
    const mismatches: string[] = [];
    for (const key of zhKeys) {
      const zhVal = zhMessages[key];
      const enVal = enMessages[key];
      if (!ALLOW_EMPTY_IN_ONE_LOCALE.has(key) && (!zhVal.trim() || !enVal.trim())) {
        mismatches.push(`empty:${key}`);
      }
      const zhVars = extractPlaceholders(zhVal);
      const enVars = extractPlaceholders(enVal);
      if (zhVars.join(",") !== enVars.join(",")) {
        mismatches.push(`vars:${key} zh=[${zhVars.join(",")}] en=[${enVars.join(",")}]`);
      }
    }
    expect(mismatches).toEqual([]);
  });

  it("interpolates variables and switches output by locale", () => {
    expect(tFor("zh", "common.brand")).toBe("说吧!");
    expect(tFor("en", "common.brand")).toBe("SayIt");
    expect(tFor("zh", "common.language.zh")).toBe("中文");
    expect(tFor("en", "common.language.zh")).toBe("中文");
    expect(tFor("zh", "common.language.en")).toBe("English");
    expect(tFor("en", "common.language.en")).toBe("English");
  });
});

describe("i18n store and catalog localization", () => {
  beforeEach(() => {
    hydrateLocale({ locale: "system" }, "zh");
  });

  it("hydrates system preference and updates document lang live", () => {
    hydrateLocale({ locale: "system" }, "en");
    expect(useLocaleStore.getState().preference).toBe("system");
    expect(useLocaleStore.getState().locale).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(t("common.brand")).toBe("SayIt");

    applyLiveLocaleChange({ locale: "zh", resolved: "zh", systemLocale: "en" });
    expect(useLocaleStore.getState().locale).toBe("zh");
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(t("common.brand")).toBe("说吧!");
  });

  it("localizes built-in provider, field, model, and scene names", () => {
    expect(localizeProviderName("bailian", "阿里云百炼", "en")).toBe("Alibaba DashScope");
    expect(localizeProviderName("volcengine", "火山引擎", "en")).toBe("Volcengine");
    expect(localizeProviderFieldLabel("volcengine", "apiKey", "语音 API Key", "en")).toBe("Speech API Key");
    expect(localizeModelLabel("apple-speech-transcriber-live", "Apple 系统本地识别", "en")).toBe("Apple On-Device Speech");
    expect(localizeSceneName("AI 对话", "en")).toBe("AI Chat");
    expect(localizeSceneName("聊天", "zh")).toBe("聊天");
  });
});
