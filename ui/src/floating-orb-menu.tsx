import { StrictMode, useEffect, useRef, useState, type CSSProperties } from "react";
import { createRoot } from "react-dom/client";
import { PanelTopOpen, Power, RotateCcw } from "lucide-react";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { CMD, EVT, cmd, type FloatingOrbSettings } from "@/lib/tauri";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { RangeInput } from "@/components/ui/RangeInput";
import { Switch } from "@/components/ui/Switch";
import { applySystemGlassToDocument } from "@/store/useThemeStore";
import { useEntryTheme } from "@/hooks/useEntryTheme";
import { useEntryLocale } from "@/hooks/useEntryLocale";
import { tFor, useT, type Locale } from "@/i18n";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_OPACITY_RANGE,
  FLOATING_ORB_SIZE_PERCENT_RANGE,
  normalizeFloatingOrbAppearance,
} from "@/floating-orb/interaction";
import "@/index.css";
import "@/floating-orb-menu.css";

type Appearance = ReturnType<typeof normalizeFloatingOrbAppearance>;
const resolveOrbMenuWindowTitle = (locale: Locale) => tFor(locale, "assistant.orbMenuWindowTitle");

function FloatingOrbMenuApp() {
  useEntryTheme();
  useEntryLocale(resolveOrbMenuWindowTitle);
  const t = useT();
  const [appearance, setAppearance] = useState<Appearance>(DEFAULT_FLOATING_ORB_APPEARANCE);
  const [autoEnter, setAutoEnter] = useState(false);
  const [error, setError] = useState("");
  const appearanceRef = useRef<Appearance>(DEFAULT_FLOATING_ORB_APPEARANCE);
  const updateRevision = useRef(0);

  const receive = (value: Partial<Appearance>) => {
    const next = normalizeFloatingOrbAppearance(value);
    appearanceRef.current = next;
    setAppearance(next);
    applySystemGlassToDocument(next);
  };

  const hideMenu = () => {
    void cmd(CMD.hideFloatingOrbMenu).catch(() => undefined);
  };

  useEffect(() => {
    void cmd<FloatingOrbSettings>(CMD.getFloatingOrbSettings).then((settings) => {
      receive(settings);
      setAutoEnter(settings.autoEnter === true);
    }).catch((reason) => {
      setError(String(reason));
    });
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") hideMenu();
    };
    window.addEventListener("blur", hideMenu);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("blur", hideMenu);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  useTauriEvent<FloatingOrbSettings>(EVT.floatingOrbConfig, (settings) => {
    receive(settings);
    setAutoEnter(settings.autoEnter === true);
  });
  const update = (patch: Partial<Appearance>) => {
    const revision = ++updateRevision.current;
    const next = normalizeFloatingOrbAppearance({ ...appearanceRef.current, ...patch });
    appearanceRef.current = next;
    setAppearance(next);
    setError("");
    void cmd<FloatingOrbSettings>(CMD.setFloatingOrbAppearance, { ...next })
      .then((value) => {
        if (revision === updateRevision.current) receive(value);
      })
      .catch((reason) => {
        if (revision === updateRevision.current) setError(String(reason));
      });
  };

  const toggleAutoEnter = (checked: boolean) => {
    setAutoEnter(checked);
    setError("");
    void cmd<FloatingOrbSettings>(CMD.setFloatingOrbAutoEnter, { enabled: checked })
      .then((settings) => setAutoEnter(settings.autoEnter === true))
      .catch((reason) => {
        setAutoEnter(!checked);
        setError(String(reason));
      });
  };

  const disable = () => {
    setError("");
    void cmd(CMD.setFloatingOrbEnabled, { enabled: false }).catch((reason) => {
      setError(String(reason));
    });
  };

  const openMainWindow = () => {
    setError("");
    void cmd(CMD.floatingOrbOpenMainWindow).catch((reason) => setError(String(reason)));
  };

  return (
    <main
      className={`orb-menu-panel${appearance.glassEnabled ? " glass" : ""}`}
      style={{
        "--glass-tint": `${appearance.glassTint}%`,
        "--glass-border": `${appearance.glassBorder}%`,
      } as CSSProperties}
    >
      <header className="orb-menu-header">
        <strong>{t("assistant.orbMenuWindowTitle")}</strong>
        <button
          type="button"
          className="orb-menu-close"
          aria-label={t("assistant.orbMenu.closeAria")}
          onClick={hideMenu}
        >
          ×
        </button>
      </header>

      <div className="orb-menu-content">
        <label className="orb-menu-field">
          <span><span>{t("assistant.orbMenu.size")}</span><output>{(appearance.sizePercent / 10).toFixed(1)}%</output></span>
          <RangeInput
            ariaLabel={t("assistant.orbMenu.sizeAria")}
            min={FLOATING_ORB_SIZE_PERCENT_RANGE.min}
            max={FLOATING_ORB_SIZE_PERCENT_RANGE.max}
            step={1}
            value={appearance.sizePercent}
            onChange={(sizePercent) => update({ sizePercent })}
          />
        </label>

        <label className="orb-menu-field">
          <span><span>{t("assistant.orbMenu.opacity")}</span><output>{appearance.opacity}%</output></span>
          <RangeInput
            ariaLabel={t("assistant.orbMenu.opacityAria")}
            min={FLOATING_ORB_OPACITY_RANGE.min}
            max={FLOATING_ORB_OPACITY_RANGE.max}
            step={1}
            value={appearance.opacity}
            onChange={(opacity) => update({ opacity })}
          />
        </label>

        <div className="orb-menu-toggle">
          <span><strong>{t("assistant.orbMenu.autoEnter")}</strong><small>{t("assistant.orbMenu.autoEnterHint")}</small></span>
          <Switch checked={autoEnter} onChange={toggleAutoEnter} label={t("assistant.orbMenu.autoEnter")} />
        </div>

        <div className="orb-menu-actions">
          <button type="button" className="orb-menu-action" onClick={openMainWindow}>
            <PanelTopOpen aria-hidden />
            <span><strong>{t("assistant.orbMenu.openMain")}</strong><small>{t("assistant.orbMenu.openMainHint")}</small></span>
          </button>
          <button
            type="button"
            className="orb-menu-action"
            onClick={() => update({
              sizePercent: DEFAULT_FLOATING_ORB_APPEARANCE.sizePercent,
              opacity: DEFAULT_FLOATING_ORB_APPEARANCE.opacity,
            })}
          >
            <RotateCcw aria-hidden />
            <span><strong>{t("assistant.orbMenu.resetDisplay")}</strong><small>{t("assistant.orbMenu.resetDisplayHint")}</small></span>
          </button>
          <button type="button" className="orb-menu-action danger" onClick={disable}>
            <Power aria-hidden />
            <span><strong>{t("assistant.orbMenu.disable")}</strong><small>{t("assistant.orbMenu.disableHint")}</small></span>
          </button>
        </div>
        {error && <p className="orb-menu-error" role="alert">{error}</p>}
      </div>
    </main>
  );
}

createRoot(document.getElementById("floating-orb-menu-root")!).render(
  <StrictMode>
    <PageErrorBoundary>
      <FloatingOrbMenuApp />
    </PageErrorBoundary>
  </StrictMode>,
);
