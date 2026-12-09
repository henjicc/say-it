import { useCallback, useEffect, useRef } from "react";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd, type AppSnapshot } from "@/lib/tauri";
import { applyThemeToDocument, subscribeSystemTone, type AccentTheme } from "@/store/useThemeStore";

/**
 * 给主窗口以外的独立入口初始化主题，并跟随后续的主题变更与系统深浅色切换。
 *
 * 主题是运行时切换的：亮色令牌靠 `<html data-ui-tone="light">` 生效，强调色靠覆写
 * `--color-*` 生效，而这两件事只有 `App.tsx` 在做。任何不初始化主题的入口都会一直按
 * 暗色默认值渲染——亮色主题下整窗错色，强调色也不跟随。
 *
 * 每个独立入口都是自己的 document，所以初始化必须逐窗做一次，不能靠主窗口代劳。
 */
export function useEntryTheme() {
  const latestThemeRef = useRef<Partial<AccentTheme>>({});
  const receivedLiveRef = useRef(false);

  const apply = useCallback((theme: Partial<AccentTheme>) => {
    latestThemeRef.current = theme;
    applyThemeToDocument(theme);
  }, []);

  const applyLive = useCallback((theme: Partial<AccentTheme>) => {
    receivedLiveRef.current = true;
    apply(theme);
  }, [apply]);

  useEffect(() => {
    let cancelled = false;
    void cmd<AppSnapshot>(CMD.getAppSnapshot)
      .then((snapshot) => {
        if (!cancelled && !receivedLiveRef.current) {
          apply(snapshot.settings.theme as Partial<AccentTheme>);
        }
      })
      .catch(() => undefined);
    const unsubscribe = subscribeSystemTone((systemTone) => {
      applyThemeToDocument(latestThemeRef.current, document, systemTone);
    });
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [apply]);

  useTauriEvent<Partial<AccentTheme>>(EVT.themeChanged, applyLive);
}
