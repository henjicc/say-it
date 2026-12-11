import { CMD, cmd, type AppSettings, type AppSnapshot } from "@/lib/tauri";
import { hydrateDictPrefs, useDictPrefs } from "@/store/useDictPrefs";
import { hydrateSubtitlePrefs, useSubtitleStore } from "@/store/useSubtitleStore";
import { hydrateComparePrefs, useCompareStore } from "@/store/useCompareStore";
import { hydrateCustomizationPrefs } from "@/store/useCustomizationStore";
import { hydrateTranslationPrefs } from "@/store/useTranslationStore";
import { hydrateTheme, useThemeStore } from "@/store/useThemeStore";
import { hydrateDeveloperMode } from "@/store/useDeveloperStore";
import { loadModelCatalog } from "@/features/asr/modelRegistry";
import { hydrateModelOptions, DEFAULT_FILE_ASR_MODEL } from "@/features/asr/modelOptions";
import { useProviderStore } from "@/store/useProviderStore";
import { hydrateTranscriptionPrefs, useTranscriptionStore } from "@/store/useTranscriptionStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { hydrateAppSettings } from "@/store/useAppSettingsStore";

function json(key: string): Record<string, unknown> | undefined {
  try { const raw = localStorage.getItem(key); return raw ? JSON.parse(raw) : undefined; } catch { return undefined; }
}

function apply(settings: AppSettings): boolean {
  hydrateAppSettings(settings);
  const dictationNeedsSync = hydrateDictPrefs(settings.dictationPrefs);
  hydrateSubtitlePrefs(settings.subtitlePrefs);
  hydrateComparePrefs(settings.comparePrefs); hydrateTheme(settings.theme);
  hydrateCustomizationPrefs(settings.customizationPrefs);
  hydrateTranslationPrefs(settings.translationPrefs);
  hydrateTranscriptionPrefs(settings.transcriptionPrefs);
  hydrateDeveloperMode(settings.diagnosticsPrefs);
  // 旧 Data URL 仅作迁移兼容镜像；运行时和设置页试听均由 Rust 原生播放。
  return dictationNeedsSync;
}

export async function initializeSettings(): Promise<void> {
  const catalog = await loadModelCatalog();
  hydrateModelOptions();
  useProviderStore.getState().hydrateCatalog(catalog.providers);
  if (!useTranscriptionStore.getState().params.model) {
    useTranscriptionStore.getState().setParams({ model: DEFAULT_FILE_ASR_MODEL });
  }
  const snapshot = await cmd<AppSnapshot>(CMD.getAppSnapshot);
  const settings = snapshot.settings.legacyImported
    ? snapshot.settings
    : await cmd<AppSettings>(CMD.importLegacySettings, {
        legacy: {
          dictationPrefs: json("sayItDictPrefs") ?? useDictPrefs.getState().prefs,
          subtitlePrefs: json("sayItSubtitlePrefs") ?? useSubtitleStore.getState().prefs,
          comparePrefs: json("sayItComparePrefs") ?? useCompareStore.getState().prefs,
          theme: json("sayItAccentTheme") ?? useThemeStore.getState().theme,
          customCueStart: localStorage.getItem("dictCueStartData"),
          customCueEnd: localStorage.getItem("dictCueEndData"),
        },
      });
  useFloatingOrbStore.getState().hydrate(snapshot.floatingOrb);
  useMouseGestureStore.getState().hydrate(snapshot.mouseGesture);
  if (apply(settings)) {
    await useDictPrefs.getState().patch({});
  }
}
