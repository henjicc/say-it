import { describe, expect, it, beforeEach } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import {
  detectBrowserSystemLocale,
  localeFromLanguageTag,
  parseLocalePreference,
  resolveLocale,
} from "./locale";
import { enMessages, zhHantMessages, zhMessages, type MessageKey } from "./locales";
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
import { LanguageSelect } from "@/components/ui/LanguageSelect";

function extractPlaceholders(template: string): string[] {
  // 忽略业务模板里的双花括号变量（如 {{date}}、{{text}}），只校验单花括号插值参数。
  const withoutDoubleBraces = template.replace(/\{\{[a-zA-Z0-9_]+\}\}/g, "");
  return Array.from(new Set([...withoutDoubleBraces.matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((m) => m[1]))).sort();
}

describe("i18n locale resolution", () => {
  it("resolves Simplified Chinese tags to zh-Hans", () => {
    for (const tag of ["zh", "ZH", "zh-CN", "zh_CN", "zh-Hans", "zh-Hans-CN", "zh-SG"]) {
      expect(localeFromLanguageTag(tag), `tag=${tag}`).toBe("zh-Hans");
    }
  });

  it("resolves Traditional Chinese tags to zh-Hant", () => {
    for (const tag of [
      "zh-TW",
      "zh_TW",
      "zh_TW.UTF-8",
      "zh-HK",
      "zh-MO",
      "zh-Hant",
      "zh-Hant-TW",
      "zh-Hant-HK",
      "zh-Hant-MO",
    ]) {
      expect(localeFromLanguageTag(tag), `tag=${tag}`).toBe("zh-Hant");
    }
  });

  it("resolves all non-Chinese tags to en", () => {
    for (const tag of ["en", "en-US", "en-GB", "ja", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES", "", null, undefined]) {
      expect(localeFromLanguageTag(tag), `tag=${String(tag)}`).toBe("en");
    }
  });

  it("detects system locale from primary preferred language", () => {
    expect(detectBrowserSystemLocale(["zh-CN", "en-US"])).toBe("zh-Hans");
    expect(detectBrowserSystemLocale(["zh-TW", "en-US"])).toBe("zh-Hant");
    expect(detectBrowserSystemLocale(["zh-HK"])).toBe("zh-Hant");
    expect(detectBrowserSystemLocale(["en-US", "zh-CN"])).toBe("en");
    expect(detectBrowserSystemLocale(["ja-JP", "zh-CN"])).toBe("en");
    expect(detectBrowserSystemLocale([])).toBe("en");
  });

  it("defaults preference to system, migrates legacy zh, and honors explicit overrides", () => {
    expect(parseLocalePreference(undefined)).toBe("system");
    expect(parseLocalePreference("")).toBe("system");
    expect(parseLocalePreference("fr")).toBe("system");
    expect(parseLocalePreference("zh")).toBe("zh-Hans");
    expect(parseLocalePreference("zh-Hans")).toBe("zh-Hans");
    expect(parseLocalePreference("zh-Hant")).toBe("zh-Hant");
    expect(parseLocalePreference("zh-TW")).toBe("zh-Hant");
    expect(parseLocalePreference("en")).toBe("en");

    expect(resolveLocale("system", "zh-Hans")).toBe("zh-Hans");
    expect(resolveLocale("system", "zh-Hant")).toBe("zh-Hant");
    expect(resolveLocale("system", "en")).toBe("en");
    expect(resolveLocale("zh-Hans", "en")).toBe("zh-Hans");
    expect(resolveLocale("zh-Hant", "zh-Hans")).toBe("zh-Hant");
    expect(resolveLocale("en", "zh-Hant")).toBe("en");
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

  it("keeps zh-Hans, zh-Hant, and en keys, non-empty values, and interpolation placeholders in sync", () => {
    const zhKeys = Object.keys(zhMessages) as MessageKey[];
    expect(Object.keys(zhHantMessages).sort()).toEqual([...zhKeys].sort());
    expect(Object.keys(enMessages).sort()).toEqual([...zhKeys].sort());

    const ALLOW_EMPTY_IN_ONE_LOCALE = new Set<MessageKey>(["onboarding.demo.polish.text4"]);
    const mismatches: string[] = [];
    for (const key of zhKeys) {
      const zhVal = zhMessages[key];
      const hantVal = zhHantMessages[key];
      const enVal = enMessages[key];
      if (!ALLOW_EMPTY_IN_ONE_LOCALE.has(key) && (!zhVal.trim() || !hantVal.trim() || !enVal.trim())) {
        mismatches.push(`empty:${key}`);
      }
      const zhVars = extractPlaceholders(zhVal).join(",");
      const hantVars = extractPlaceholders(hantVal).join(",");
      const enVars = extractPlaceholders(enVal).join(",");
      if (zhVars !== hantVars || zhVars !== enVars) {
        mismatches.push(`vars:${key} zh=[${zhVars}] zh-Hant=[${hantVars}] en=[${enVars}]`);
      }
    }
    expect(mismatches).toEqual([]);
  });

  it("switches output across zh-Hans, zh-Hant, and en", () => {
    expect(tFor("zh-Hans", "common.brand")).toBe("说吧!");
    expect(tFor("zh-Hant", "common.brand")).toBe("說吧!");
    expect(tFor("en", "common.brand")).toBe("SayIt");
    expect(tFor("zh-Hans", "common.language.zhHans")).toBe("简体中文");
    expect(tFor("zh-Hant", "common.language.zhHant")).toBe("繁體中文");
    expect(tFor("en", "common.language.en")).toBe("English");
  });
});

describe("i18n store, LanguageSelect, and catalog localization", () => {
  beforeEach(() => {
    hydrateLocale({ locale: "system" }, "zh-Hans");
  });

  it("hydrates system preference and updates document lang live", () => {
    hydrateLocale({ locale: "system" }, "en");
    expect(useLocaleStore.getState().preference).toBe("system");
    expect(useLocaleStore.getState().locale).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(t("common.brand")).toBe("SayIt");

    applyLiveLocaleChange({ locale: "zh-Hant", resolved: "zh-Hant", systemLocale: "en" });
    expect(useLocaleStore.getState().locale).toBe("zh-Hant");
    expect(document.documentElement.lang).toBe("zh-Hant");
    expect(t("common.brand")).toBe("說吧!");
  });

  it("keeps the Follow System option strictly in the user's OS system language regardless of active UI locale", () => {
    // 系统为简体中文，即使用户把界面切到英文，「跟随系统」选项仍显示简体「跟随系统」
    hydrateLocale({ locale: "en" }, "zh-Hans");
    const { rerender } = render(<LanguageSelect />);
    fireEvent.click(screen.getByRole("combobox", { name: "Language" }));
    expect(screen.getByRole("option", { name: "跟随系统" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "简体中文" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "繁體中文" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "English" })).toBeInTheDocument();

    // 系统为繁体中文，即使界面切到英文，选项仍显示「跟隨系統」
    hydrateLocale({ locale: "en" }, "zh-Hant");
    rerender(<LanguageSelect />);
    expect(screen.getByRole("option", { name: "跟隨系統" })).toBeInTheDocument();

    // 系统为英文，即使界面切到简体中文，选项仍显示「Follow System」
    hydrateLocale({ locale: "zh-Hans" }, "en");
    rerender(<LanguageSelect />);
    expect(screen.getByRole("option", { name: "Follow System" })).toBeInTheDocument();
  });

  it("localizes built-in provider, field, model, and scene names across all 3 locales", () => {
    expect(localizeProviderName("bailian", "阿里云百炼", "zh-Hant")).toBe("阿里雲百煉");
    expect(localizeProviderName("siliconflow", "硅基流动", "zh-Hant")).toBe("矽基流動");
    expect(localizeProviderName("bailian", "阿里云百炼", "en")).toBe("Alibaba DashScope");
    expect(localizeProviderFieldLabel("volcengine", "apiKey", "语音 API Key", "zh-Hant")).toBe("語音 API Key");
    expect(localizeProviderFieldLabel("volcengine", "apiKey", "语音 API Key", "en")).toBe("Speech API Key");
    expect(localizeModelLabel("apple-speech-transcriber-live", "Apple 系统本地识别", "zh-Hant")).toBe("Apple 系統本機辨識");
    expect(localizeModelLabel("apple-speech-transcriber-live", "Apple 系统本地识别", "en")).toBe("Apple On-Device Speech");
    expect(localizeSceneName("代码编辑器", "zh-Hant")).toBe("程式碼編輯器");
    expect(localizeSceneName("AI 对话", "en")).toBe("AI Chat");
  });
});
