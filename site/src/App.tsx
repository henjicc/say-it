import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { MESSAGES, type Locale } from "./i18n/messages";
import {
  detectPlatform,
  fallbackReleaseInfo,
  fetchLatestRelease,
  type ReleaseInfo,
} from "./lib/releases";
import { DownloadIcon } from "./components/Icons";
import { TopBar } from "./components/TopBar";
import { HeroScene } from "./scenes/HeroScene";
import { ModelsScene } from "./scenes/ModelsScene";
import { TriggersScene } from "./scenes/TriggersScene";
import { SubtitleScene } from "./scenes/SubtitleScene";
import { MoreScene } from "./scenes/MoreScene";
import { DownloadScene } from "./scenes/DownloadScene";

const TOTAL_SCENES = 6;
const TRANSITION_LOCK_MS = 560;
const WHEEL_THRESHOLD = 30;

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

function sceneStateClass(index: number, current: number): string {
  if (index === current) return "is-active";
  return index < current ? "is-above" : "is-below";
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
      }, 140);
      if (Math.abs(wheelAccumRef.current) >= WHEEL_THRESHOLD) {
        stepScene(wheelAccumRef.current > 0 ? 1 : -1);
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      const targetTag = (event.target as HTMLElement | null)?.tagName;
      const isInteractive =
        targetTag === "BUTTON" || targetTag === "A" || targetTag === "SUMMARY";
      if (event.key === "ArrowDown" || event.key === "PageDown") {
        event.preventDefault();
        stepScene(1);
      } else if (event.key === " " && !isInteractive) {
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
      if (Math.abs(dy) > 34) {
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

  const primaryDownloadUrl =
    platform === "mac" ? release.macArm.primaryUrl : release.windows.primaryUrl;

  const renderVisual = (index: number) => {
    switch (index) {
      case 0:
        return <HeroScene messages={messages} localeKey={locale} />;
      case 1:
        return <ModelsScene messages={messages} />;
      case 2:
        return <TriggersScene messages={messages} localeKey={locale} />;
      case 3:
        return <SubtitleScene messages={messages} active={current === 3} />;
      default:
        return <MoreScene messages={messages} active={current === 4} />;
    }
  };

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden select-none">
      {/* 顶栏：居中 1140px 光学视觉框，1px 细线收口 */}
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

      {/* 主舞台：紧致近距 1080px 焦点区，一眼兼顾标题与右侧动效，错峰景深切幕 */}
      <main className="relative min-h-0 flex-1 overflow-hidden">
        {messages.slides.map((slide, index) => {
          const isDownload = index === TOTAL_SCENES - 1;
          const HeadingTag = index === 0 ? "h1" : "h2";

          return (
            <section
              key={index}
              className={`scene-layer ${sceneStateClass(index, current)}`}
              aria-hidden={current !== index}
            >
              <div className="mx-auto flex h-full w-full max-w-[1140px] items-center px-6 py-6 sm:px-10">
                {isDownload ? (
                  <DownloadScene messages={messages} release={release} platform={platform} />
                ) : (
                  <div className="grid w-full grid-cols-1 items-center gap-10 lg:grid-cols-[380px_minmax(0,1fr)] lg:gap-14">
                    {/* 左：聚光核心文案（紧凑 380px，视线零跳跃） */}
                    <div className="scene-copy flex flex-col items-start text-left">
                      <div
                        className="flex items-center gap-2 text-xs font-medium tracking-wide"
                        style={{ color: "var(--si-accent-text)" }}
                      >
                        <span className="si-mono">0{index + 1}</span>
                        <span style={{ color: "var(--si-fg-faint)" }}>—</span>
                        <span>{slide.eyebrow}</span>
                      </div>

                      <HeadingTag
                        className="mt-3 text-4xl font-semibold tracking-tight sm:text-5xl"
                        style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
                      >
                        {slide.title}
                      </HeadingTag>

                      <p
                        className="mt-4 text-sm leading-relaxed sm:text-base"
                        style={{ color: "var(--si-fg-muted)" }}
                      >
                        {slide.subtitle}
                      </p>

                      {index === 0 ? (
                        <>
                          <div className="mt-7 flex flex-wrap items-center gap-3">
                            <a
                              href={primaryDownloadUrl}
                              target="_blank"
                              rel="noreferrer"
                              className="si-btn inline-flex h-11 items-center gap-2 px-5 text-sm font-medium no-underline"
                            >
                              <DownloadIcon />
                              <span>
                                {platform === "mac" ? messages.heroCtaMac : messages.heroCtaWin}
                              </span>
                            </a>
                            <button
                              type="button"
                              onClick={() => goTo(TOTAL_SCENES - 1)}
                              className="si-ghost inline-flex h-11 items-center px-4 text-sm"
                            >
                              {messages.heroCtaSecondary}
                            </button>
                          </div>

                          <div
                            className="mt-8 grid w-full grid-cols-3 gap-4 border-t pt-5"
                            style={{ borderColor: "var(--si-line)" }}
                          >
                            {messages.bottomMetrics.map((metric) => (
                              <div key={metric.label}>
                                <div
                                  className="si-mono text-sm font-semibold"
                                  style={{ color: "var(--si-fg)" }}
                                >
                                  {metric.value}
                                </div>
                                <div
                                  className="mt-0.5 text-xs"
                                  style={{ color: "var(--si-fg-subtle)" }}
                                >
                                  {metric.label}
                                </div>
                              </div>
                            ))}
                          </div>
                        </>
                      ) : (
                        <ul
                          className="mt-7 w-full divide-y border-t"
                          style={{ borderColor: "var(--si-line)" }}
                        >
                          {slide.specs.map((spec, specIdx) => (
                            <li
                              key={spec}
                              className="flex items-center gap-3 py-3 text-xs sm:text-sm"
                              style={{
                                borderColor: "var(--si-line)",
                                color: "var(--si-fg-muted)",
                              }}
                            >
                              <span
                                className="si-mono text-xs"
                                style={{ color: "var(--si-fg-faint)" }}
                              >
                                0{specIdx + 1}
                              </span>
                              <span>{spec}</span>
                            </li>
                          ))}
                        </ul>
                      )}
                    </div>

                    {/* 右：无外框开放式动效演示（紧贴左栏 56px，单视线完整收尽） */}
                    <div className="scene-visual flex w-full items-center justify-center lg:justify-end">
                      {renderVisual(index)}
                    </div>
                  </div>
                )}
              </div>
            </section>
          );
        })}
      </main>

      {/* 底栏：固定 6 幕章节切换 Dock + 丝滑跟随蓝条，稳稳收住底部视觉重心 */}
      <footer className="z-40 flex-none">
        <nav
          className="relative mx-auto grid h-16 w-full max-w-[1140px] grid-cols-6 border-t px-6 sm:px-10"
          style={{ borderColor: "var(--si-line)" }}
          aria-label="Chapters"
        >
          {/* 丝滑跟滑的 2px 蓝色章节指示条 */}
          <div className="pointer-events-none absolute inset-x-6 -top-[1px] h-[2px] sm:inset-x-10">
            <div
              className="chapter-indicator h-full"
              style={{
                width: `${100 / TOTAL_SCENES}%`,
                transform: `translate3d(${current * 100}%, 0, 0)`,
                background: "var(--si-accent)",
              }}
            />
          </div>

          {messages.navTabs.map((label, index) => {
            const isCurrent = index === current;
            return (
              <button
                key={label}
                type="button"
                onClick={() => goTo(index)}
                aria-current={isCurrent ? "page" : undefined}
                className="chapter-tab flex cursor-pointer items-center justify-center gap-2 border-0 bg-transparent px-1 text-xs transition-colors sm:justify-start"
                style={{
                  color: isCurrent ? "var(--si-fg)" : "var(--si-fg-subtle)",
                }}
              >
                <span
                  className="si-mono text-xs"
                  style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-faint)" }}
                >
                  0{index + 1}
                </span>
                <span className={`hidden sm:inline ${isCurrent ? "font-semibold" : "font-normal"}`}>
                  {label}
                </span>
              </button>
            );
          })}
        </nav>
      </footer>
    </div>
  );
}
