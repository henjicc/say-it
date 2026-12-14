import { create } from "zustand";
import { CMD, cmd } from "@/lib/tauri";
import {
  detectBrowserSystemLocale,
  parseLocalePreference,
  parseResolvedLocale,
  resolveLocale,
  toHtmlLang,
  type Locale,
  type LocalePreference,
} from "@/i18n/locale";

const LOCALE_STORAGE_KEY = "sayItUiLocale";

export interface LocaleChangedPayload {
  locale?: LocalePreference;
  resolved?: Locale;
  systemLocale?: Locale;
}

interface LocaleState {
  preference: LocalePreference;
  systemLocale: Locale;
  locale: Locale;
  /** 每次后端提交语言变更后递增，供需要重拉后端本地化文本的视图安全订阅。 */
  backendLocaleSeq: number;
  setPreference: (preference: LocalePreference) => void;
}

function readStoredPreference(): LocalePreference {
  try {
    if (typeof window === "undefined") return "system";
    return parseLocalePreference(window.localStorage.getItem(LOCALE_STORAGE_KEY));
  } catch {
    return "system";
  }
}

function writeStoredPreference(preference: LocalePreference): void {
  try {
    if (typeof window !== "undefined") {
      window.localStorage.setItem(LOCALE_STORAGE_KEY, preference);
    }
  } catch {
    // 忽略受限存储
  }
}

export function applyLocaleToDocument(locale: Locale, targetDocument: Document = document, title?: string): void {
  if (typeof targetDocument === "undefined") return;
  targetDocument.documentElement.lang = toHtmlLang(locale);
  targetDocument.documentElement.dataset.uiLocale = locale;
  if (title !== undefined) {
    targetDocument.title = title;
  }
}

let pendingLocale: LocalePreference | null = null;
let flushingLocale = false;

async function flushLocaleToBackend() {
  if (flushingLocale) return;
  flushingLocale = true;
  try {
    while (pendingLocale !== null) {
      const next = pendingLocale;
      pendingLocale = null;
      await cmd(CMD.updateAppSettings, { domain: "ui", value: { locale: next } });
    }
    useLocaleStore.setState((state) => ({ backendLocaleSeq: state.backendLocaleSeq + 1 }));
  } catch (error) {
    console.error("Failed to persist UI locale", error);
  } finally {
    flushingLocale = false;
    if (pendingLocale !== null) {
      void flushLocaleToBackend();
    }
  }
}

const initialSystemLocale = detectBrowserSystemLocale();
const initialPreference = readStoredPreference();
const initialResolved = resolveLocale(initialPreference, initialSystemLocale);

export const useLocaleStore = create<LocaleState>((set, get) => ({
  preference: initialPreference,
  systemLocale: initialSystemLocale,
  locale: initialResolved,
  backendLocaleSeq: 0,
  setPreference: (preference) => {
    const normalized = parseLocalePreference(preference);
    const systemLocale = get().systemLocale;
    const resolved = resolveLocale(normalized, systemLocale);
    writeStoredPreference(normalized);
    set({ preference: normalized, locale: resolved });
    if (typeof document !== "undefined") {
      applyLocaleToDocument(resolved, document);
    }
    pendingLocale = normalized;
    void flushLocaleToBackend();
  },
}));

export function hydrateLocale(
  uiPrefs: Record<string, unknown> | undefined,
  backendSystemLocale?: unknown,
): void {
  const systemLocale = parseResolvedLocale(backendSystemLocale) ?? detectBrowserSystemLocale();
  const preference = parseLocalePreference(uiPrefs?.locale);
  const resolved = resolveLocale(preference, systemLocale);
  writeStoredPreference(preference);
  useLocaleStore.setState({ preference, systemLocale, locale: resolved });
  if (typeof document !== "undefined") {
    applyLocaleToDocument(resolved, document);
  }
}

export function applyLiveLocaleChange(payload: LocaleChangedPayload | undefined): void {
  if (!payload) return;
  // 本地仍有未落盘的语言切换时忽略后端回推的旧事件，防止快速连点时界面回跳。
  if (flushingLocale || pendingLocale !== null) return;
  const current = useLocaleStore.getState();
  const systemLocale = parseResolvedLocale(payload.systemLocale) ?? current.systemLocale;
  const preference = payload.locale !== undefined ? parseLocalePreference(payload.locale) : current.preference;
  const resolved = parseResolvedLocale(payload.resolved) ?? resolveLocale(preference, systemLocale);
  writeStoredPreference(preference);
  const changed = resolved !== current.locale;
  useLocaleStore.setState({
    preference,
    systemLocale,
    locale: resolved,
    backendLocaleSeq: changed ? current.backendLocaleSeq + 1 : current.backendLocaleSeq,
  });
  if (typeof document !== "undefined") {
    applyLocaleToDocument(resolved, document);
  }
}
