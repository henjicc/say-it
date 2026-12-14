import { modelInfo, useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { useT, type MessageKey } from "@/i18n";
import { useTranslationStore } from "@/store/useTranslationStore";

export interface TranslationLanguageOption {
  value: string;
  label: string;
  disabled?: boolean;
}

/** Qwen-MT 支持 92 种语种，这里收录常用子集；用代码而非英文名，API 两者都接受。 */
const COMMON_LANGUAGE_KEYS: ReadonlyArray<{ value: string; key: MessageKey }> = [
  { value: "en", key: "common.lang.en" },
  { value: "zh", key: "common.lang.zh" },
  { value: "zh_tw", key: "common.lang.zh_tw" },
  { value: "ja", key: "common.lang.ja" },
  { value: "ko", key: "common.lang.ko" },
  { value: "yue", key: "common.lang.yue" },
  { value: "ru", key: "common.lang.ru" },
  { value: "es", key: "common.lang.es" },
  { value: "fr", key: "common.lang.fr" },
  { value: "de", key: "common.lang.de" },
  { value: "it", key: "common.lang.it" },
  { value: "pt", key: "common.lang.pt" },
  { value: "nl", key: "common.lang.nl" },
  { value: "pl", key: "common.lang.pl" },
  { value: "tr", key: "common.lang.tr" },
  { value: "vi", key: "common.lang.vi" },
  { value: "th", key: "common.lang.th" },
  { value: "id", key: "common.lang.id" },
  { value: "ms", key: "common.lang.ms" },
  { value: "ar", key: "common.lang.ar" },
  { value: "hi", key: "common.lang.hi" },
  { value: "bn", key: "common.lang.bn" },
  { value: "ur", key: "common.lang.ur" },
  { value: "he", key: "common.lang.he" },
  { value: "el", key: "common.lang.el" },
  { value: "sv", key: "common.lang.sv" },
  { value: "da", key: "common.lang.da" },
  { value: "fi", key: "common.lang.fi" },
  { value: "cs", key: "common.lang.cs" },
  { value: "ro", key: "common.lang.ro" },
  { value: "uk", key: "common.lang.uk" },
  { value: "hu", key: "common.lang.hu" },
  { value: "km", key: "common.lang.km" },
  { value: "lo", key: "common.lang.lo" },
];

const EXTRA_LANGUAGE_KEYS: Record<string, MessageKey> = {
  nb: "common.lang.nb",
  hr: "common.lang.hr",
  tl: "common.lang.tl",
};

const LANGUAGE_KEY_BY_CODE: Record<string, MessageKey> = {
  auto: "common.lang.auto",
  ...Object.fromEntries(COMMON_LANGUAGE_KEYS.map((item) => [item.value, item.key])),
  ...EXTRA_LANGUAGE_KEYS,
};

export function useTranslationLanguageOptions(source: string, target: string): {
  sourceOptions: TranslationLanguageOption[];
  targetOptions: TranslationLanguageOption[];
} {
  const t = useT();
  useModelCatalogRevision();
  const prefs = useTranslationStore((state) => state.prefs);
  const labelFor = (value: string) => {
    const key = LANGUAGE_KEY_BY_CODE[value];
    return key ? t(key) : value;
  };
  const autoLanguage: TranslationLanguageOption = { value: "auto", label: t("common.lang.auto") };
  const commonLanguages: TranslationLanguageOption[] = COMMON_LANGUAGE_KEYS.map((item) => ({
    value: item.value,
    label: t(item.key),
  }));
  const keepSelectedLanguage = (options: TranslationLanguageOption[], value: string) => {
    if (options.some((option) => option.value === value)) return options;
    return [
      { value, label: t("common.lang.unsupportedByModel", { label: labelFor(value) }), disabled: true },
      ...options,
    ];
  };

  const supported = prefs.engine === "dedicated" ? modelInfo(prefs.model)?.translationLanguages : undefined;
  if (!supported) return { sourceOptions: [autoLanguage, ...commonLanguages], targetOptions: commonLanguages };

  const languages = supported.map((code) => {
    const value = code === "zh-Hant" ? "zh_tw" : code;
    return { value, label: labelFor(value) };
  });
  return {
    sourceOptions: keepSelectedLanguage([autoLanguage, ...languages], source),
    targetOptions: keepSelectedLanguage(languages, target),
  };
}

export const DEFAULT_TRANSLATION_TARGET_LANG = "zh";
export const DEFAULT_TRANSLATION_SOURCE_LANG = "auto";
