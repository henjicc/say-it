import { useCallback, useEffect, useRef } from "react";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd, type AppSnapshot } from "@/lib/tauri";
import {
  applyLiveLocaleChange,
  applyLocaleToDocument,
  hydrateLocale,
  useLocaleStore,
  type LocaleChangedPayload,
} from "@/store/useLocaleStore";
import type { Locale } from "@/i18n/locale";

/**
 * 给主窗口以外的独立入口（indicator / floating-orb / floating-orb-menu / assistant / context-debug）
 * 初始化界面语言并跟随实时语言切换。
 */
export function useEntryLocale(resolveTitle?: (locale: Locale) => string) {
  const locale = useLocaleStore((s) => s.locale);
  const receivedLiveRef = useRef(false);

  const onLiveChange = useCallback((payload: LocaleChangedPayload) => {
    receivedLiveRef.current = true;
    applyLiveLocaleChange(payload);
  }, []);

  useEffect(() => {
    let cancelled = false;
    void Promise.resolve(cmd<AppSnapshot>(CMD.getAppSnapshot))
      .then((snapshot) => {
        if (!cancelled && !receivedLiveRef.current && snapshot?.settings) {
          hydrateLocale(snapshot.settings.uiPrefs, snapshot.systemLocale);
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    applyLocaleToDocument(locale, document, resolveTitle?.(locale));
  }, [locale, resolveTitle]);

  useTauriEvent<LocaleChangedPayload>(EVT.localeChanged, onLiveChange);

  return locale;
}
