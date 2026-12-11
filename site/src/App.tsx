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
import { OnlineModelsScene } from "./scenes/OnlineModelsScene";
import { TriggersScene } from "./scenes/TriggersScene";
import { SubtitleScene } from "./scenes/SubtitleScene";
import { MoreScene } from "./scenes/MoreScene";
import { DownloadScene } from "./scenes/DownloadScene";

const TOTAL_SCENES = 7;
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
        return <ModelsScene messages={messages} active={current === 1} />;
      case 2:
        return <OnlineModelsScene messages={messages} tone={tone} active={current === 2} />;
      case 3:
        return <TriggersScene messages={messages} localeKey={locale} />;
      case 4:
        return <SubtitleScene messages={messages} active={current === 4} />;
      default:
        return <MoreScene messages={messages} active={current === 5} />;
    }
  };

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden select-none">
      {/* 顶栏 */}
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

      {/* 主舞台：居中上下结构，大号标题主导视觉，下方精巧紧凑动画收尾 */}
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
              <div className="mx-auto flex h-full w-full max-w-[1040px] flex-col items-center justify-center px-6 py-4 sm:px-10">
                {isDownload ? (
                  <DownloadScene messages={messages} release={release} platform={platform} />
                ) : (
                  <div className="flex w-full flex-col items-center">
                    {/* 上半：醒目大标题 + 清晰大副标题（无多余编号小字） */}
                    <div className="scene-copy flex max-w-[780px] flex-col items-center text-center">
                      <HeadingTag
                        className="text-4xl font-semibold tracking-tight sm:text-5xl lg:text-[60px]"
                        style={{ color: "var(--si-fg)", lineHeight: 1.1 }}
                      >
                        {slide.title}
                      </HeadingTag>

                      <p
                        className="mt-4 max-w-[660px] text-base leading-relaxed sm:text-xl"
                        style={{ color: "var(--si-fg-muted)" }}
                      >
                        {slide.subtitle}
                      </p>

                      {index === 0 && (
                        <div className="mt-6 flex flex-wrap items-center justify-center gap-3">
                          <a
                            href={primaryDownloadUrl}
                            target="_blank"
                            rel="noreferrer"
                            className="si-btn inline-flex h-11 items-center gap-2 px-6 text-sm font-medium no-underline"
                          >
                            <DownloadIcon />
                            <span>
                              {platform === "mac" ? messages.heroCtaMac : messages.heroCtaWin}
                            </span>
                          </a>
                          <button
                            type="button"
                            onClick={() => goTo(TOTAL_SCENES - 1)}
                            className="si-ghost inline-flex h-11 items-center px-5 text-sm"
                          >
                            {messages.heroCtaSecondary}
                          </button>
                        </div>
                      )}
                    </div>

                    {/* 下半：克制精巧的演示动画 */}
                    <div className="scene-visual mt-9 flex w-full justify-center sm:mt-11">
                      {renderVisual(index)}
                    </div>
                  </div>
                )}
              </div>
            </section>
          );
        })}
      </main>

      {/* 底栏：7 幕精简章节切换（无冗余数字前缀） */}
      <footer className="z-40 flex-none">
        <nav
          className="relative mx-auto grid h-15 w-full max-w-[1040px] grid-cols-7 border-t px-6 sm:px-10"
          style={{ borderColor: "var(--si-line)" }}
          aria-label="Chapters"
        >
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
                className="chapter-tab flex cursor-pointer items-center justify-center border-0 bg-transparent px-1 text-xs transition-colors sm:text-sm"
                style={{
                  color: isCurrent ? "var(--si-fg)" : "var(--si-fg-subtle)",
                  fontWeight: isCurrent ? 600 : 400,
                }}
              >
                <span className="truncate">{label}</span>
              </button>
            );
          })}
        </nav>
      </footer>
    </div>
  );
}
