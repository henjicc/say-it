import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { MESSAGES, type Locale } from "./i18n/messages";
import { detectPlatform, fallbackReleaseInfo, fetchLatestRelease, type ReleaseInfo } from "./lib/releases";
import { TopBar } from "./components/TopBar";
import { SceneRail } from "./components/SceneRail";
import { HeroScene } from "./scenes/HeroScene";
import { DictateScene } from "./scenes/DictateScene";
import { PolishScene } from "./scenes/PolishScene";
import { OrbScene } from "./scenes/OrbScene";
import { AssistantScene } from "./scenes/AssistantScene";
import { SubtitleScene } from "./scenes/SubtitleScene";
import { DownloadScene } from "./scenes/DownloadScene";

const TOTAL_SCENES = 7;
const TRANSITION_LOCK_MS = 740;
const WHEEL_THRESHOLD = 36;

type Tone = "light" | "dark";

function readInitialLocale(): Locale {
  try {
    const stored = window.localStorage.getItem("sayitSiteLocale");
    if (stored === "zh" || stored === "en") return stored;
  } catch {
    // 忽略受限存储
  }
  return "zh";
}

function readInitialTone(): Tone {
  try {
    const stored = window.localStorage.getItem("sayitSiteTone");
    if (stored === "light" || stored === "dark") return stored;
  } catch {
    // 忽略受限存储
  }
  return "light";
}

export default function App() {
  const [locale, setLocale] = useState<Locale>(readInitialLocale);
  const [tone, setTone] = useState<Tone>(readInitialTone);
  const [current, setCurrent] = useState(0);
  const [release, setRelease] = useState<ReleaseInfo>(() => fallbackReleaseInfo());

  const platform = useMemo(() => detectPlatform(), []);
  const messages = MESSAGES[locale];

  const lockedRef = useRef(false);
  const lockTimerRef = useRef<number | null>(null);
  const wheelAccumRef = useRef(0);
  const wheelResetRef = useRef<number | null>(null);
  const touchStartYRef = useRef<number | null>(null);
  const currentRef = useRef(0);

  useEffect(() => {
    currentRef.current = current;
  }, [current]);

  useEffect(() => {
    document.documentElement.dataset.tone = tone;
    try {
      window.localStorage.setItem("sayitSiteTone", tone);
    } catch {
      // 忽略受限存储
    }
  }, [tone]);

  useEffect(() => {
    document.documentElement.lang = locale === "zh" ? "zh-CN" : "en";
    document.title = messages.docTitle;
    try {
      window.localStorage.setItem("sayitSiteLocale", locale);
    } catch {
      // 忽略受限存储
    }
  }, [locale, messages.docTitle]);

  useEffect(() => {
    const controller = new AbortController();
    void fetchLatestRelease(controller.signal).then(setRelease);
    return () => controller.abort();
  }, []);

  const goTo = useCallback((target: number) => {
    const clamped = Math.max(0, Math.min(TOTAL_SCENES - 1, target));
    if (clamped === currentRef.current) return;
    currentRef.current = clamped;
    setCurrent(clamped);
  }, []);

  const stepScene = useCallback(
    (delta: 1 | -1) => {
      if (lockedRef.current) return;
      const target = currentRef.current + delta;
      if (target < 0 || target >= TOTAL_SCENES) return;
      lockedRef.current = true;
      wheelAccumRef.current = 0;
      goTo(target);
      if (lockTimerRef.current !== null) window.clearTimeout(lockTimerRef.current);
      lockTimerRef.current = window.setTimeout(() => {
        lockedRef.current = false;
        wheelAccumRef.current = 0;
      }, TRANSITION_LOCK_MS);
    },
    [goTo],
  );

  useEffect(() => {
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      if (lockedRef.current) return;
      wheelAccumRef.current += event.deltaY;
      if (wheelResetRef.current !== null) window.clearTimeout(wheelResetRef.current);
      wheelResetRef.current = window.setTimeout(() => {
        wheelAccumRef.current = 0;
      }, 150);
      if (Math.abs(wheelAccumRef.current) >= WHEEL_THRESHOLD) {
        stepScene(wheelAccumRef.current > 0 ? 1 : -1);
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "ArrowDown" || event.key === "PageDown" || event.key === " ") {
        event.preventDefault();
        stepScene(1);
      } else if (event.key === "ArrowUp" || event.key === "PageUp") {
        event.preventDefault();
        stepScene(-1);
      } else if (event.key === "Home") {
        event.preventDefault();
        goTo(0);
      } else if (event.key === "End") {
        event.preventDefault();
        goTo(TOTAL_SCENES - 1);
      }
    };

    const onTouchStart = (event: TouchEvent) => {
      touchStartYRef.current = event.touches[0]?.clientY ?? null;
    };

    const onTouchEnd = (event: TouchEvent) => {
      const startY = touchStartYRef.current;
      touchStartYRef.current = null;
      if (startY === null) return;
      const endY = event.changedTouches[0]?.clientY ?? startY;
      const dy = startY - endY;
      if (Math.abs(dy) > 36) {
        stepScene(dy > 0 ? 1 : -1);
      }
    };

    window.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("touchstart", onTouchStart, { passive: true });
    window.addEventListener("touchend", onTouchEnd, { passive: true });

    return () => {
      window.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("touchstart", onTouchStart);
      window.removeEventListener("touchend", onTouchEnd);
      if (lockTimerRef.current !== null) window.clearTimeout(lockTimerRef.current);
      if (wheelResetRef.current !== null) window.clearTimeout(wheelResetRef.current);
    };
  }, [goTo, stepScene]);

  const sceneClass = (index: number) => {
    if (index === current) return "scene is-active";
    return index < current ? "scene is-above" : "scene is-below";
  };

  return (
    <div className="relative h-screen w-screen overflow-hidden select-none">
      <TopBar
        messages={messages}
        version={release.version}
        locale={locale}
        tone={tone}
        onToggleLocale={() => setLocale((prev) => (prev === "zh" ? "en" : "zh"))}
        onToggleTone={() => setTone((prev) => (prev === "light" ? "dark" : "light"))}
        onGoHome={() => goTo(0)}
        onGoDownload={() => goTo(TOTAL_SCENES - 1)}
      />

      <SceneRail labels={messages.sceneLabels} current={current} onSelect={goTo} />

      <main className="relative h-full w-full">
        <section className={sceneClass(0)} aria-hidden={current !== 0}>
          <HeroScene
            messages={messages}
            platform={platform}
            onGoNext={() => goTo(1)}
            onGoDownload={() => goTo(TOTAL_SCENES - 1)}
          />
        </section>

        <section className={sceneClass(1)} aria-hidden={current !== 1}>
          <DictateScene messages={messages} localeKey={locale} />
        </section>

        <section className={sceneClass(2)} aria-hidden={current !== 2}>
          <PolishScene messages={messages} active={current === 2} localeKey={locale} />
        </section>

        <section className={sceneClass(3)} aria-hidden={current !== 3}>
          <OrbScene messages={messages} localeKey={locale} />
        </section>

        <section className={sceneClass(4)} aria-hidden={current !== 4}>
          <AssistantScene messages={messages} localeKey={locale} />
        </section>

        <section className={sceneClass(5)} aria-hidden={current !== 5}>
          <SubtitleScene messages={messages} active={current === 5} />
        </section>

        <section className={sceneClass(6)} aria-hidden={current !== 6}>
          <DownloadScene messages={messages} release={release} />
        </section>
      </main>
    </div>
  );
}
