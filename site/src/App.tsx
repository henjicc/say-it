import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { MESSAGES, type Locale } from "./i18n/messages";
import {
  REPO_LINKS,
  detectPlatform,
  fallbackReleaseInfo,
  fetchLatestRelease,
  type ReleaseInfo,
} from "./lib/releases";
import { AppMark, ChevronDownIcon, DownloadIcon } from "./components/Icons";
import { TopBar } from "./components/TopBar";
import { HeroScene } from "./scenes/HeroScene";
import { ModelsScene } from "./scenes/ModelsScene";
import { TriggersScene } from "./scenes/TriggersScene";
import { SubtitleScene } from "./scenes/SubtitleScene";
import { MoreScene } from "./scenes/MoreScene";
import { DownloadScene } from "./scenes/DownloadScene";

const TOTAL_SCENES = 6;
const TRANSITION_LOCK_MS = 580;
const WHEEL_THRESHOLD = 30;
const DOWNLOAD_SPEC_URLS = [REPO_LINKS.github, REPO_LINKS.changelog, REPO_LINKS.plugins] as const;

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

function slotStateClass(index: number, current: number): string {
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
  const activeSlide = messages.slides[current];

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
      case 4:
        return <MoreScene messages={messages} active={current === 4} />;
      default:
        return <DownloadScene messages={messages} release={release} platform={platform} />;
    }
  };

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden select-none">
      <TopBar
        messages={messages}
        version={release.version}
        locale={locale}
        tone={tone}
        current={current}
        onSelectSlide={goTo}
        onToggleLocale={() => setLocale((prev) => (prev === "zh" ? "en" : "zh"))}
        onToggleTone={() => setTone((prev) => (prev === "light" ? "dark" : "light"))}
        onGoHome={() => goTo(0)}
        onGoDownload={() => goTo(TOTAL_SCENES - 1)}
      />

      {/* 方案 B：瑞士精工满屏 1px 结构网格（固定骨架 + 内部层叠丝滑转场） */}
      <main className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-12">
        {/* 左 5 列：满高极简叙事区 + 贴底 3 行 1px 规格条 */}
        <section
          className="flex min-h-0 flex-col justify-between border-b md:col-span-5 md:border-b-0 md:border-r"
          style={{ background: "var(--si-bg)", borderColor: "var(--si-line)" }}
        >
          {/* 左上/中：6 幕标题与副标题层叠 */}
          <div className="relative min-h-[260px] flex-1 overflow-hidden">
            {messages.slides.map((slide, index) => {
              const HeadingTag = index === 0 ? "h1" : "h2";
              return (
                <div
                  key={index}
                  className={`slot-layer flex flex-col justify-center px-7 py-6 sm:px-10 lg:px-14 ${slotStateClass(index, current)}`}
                  aria-hidden={current !== index}
                >
                  {index === TOTAL_SCENES - 1 && (
                    <div className="mb-5">
                      <AppMark size="lg" />
                    </div>
                  )}

                  <div
                    className="flex items-center gap-2 text-xs font-medium tracking-wide"
                    style={{ color: "var(--si-accent-text)" }}
                  >
                    <span className="si-mono">0{index + 1}</span>
                    <span style={{ color: "var(--si-fg-faint)" }}>—</span>
                    <span>{slide.eyebrow}</span>
                  </div>

                  <HeadingTag
                    className="mt-3 text-3xl font-semibold tracking-tight sm:text-5xl xl:text-[52px]"
                    style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
                  >
                    {slide.title}
                  </HeadingTag>

                  <p
                    className="mt-4 max-w-[34ch] text-sm leading-relaxed sm:text-base"
                    style={{ color: "var(--si-fg-muted)" }}
                  >
                    {slide.subtitle}
                  </p>

                  {index === 0 && (
                    <div className="mt-8 flex flex-wrap items-center gap-3">
                      <a
                        href={primaryDownloadUrl}
                        target="_blank"
                        rel="noreferrer"
                        className="si-btn inline-flex h-11 items-center gap-2 px-5 text-sm font-medium no-underline"
                      >
                        <DownloadIcon />
                        <span>{platform === "mac" ? messages.heroCtaMac : messages.heroCtaWin}</span>
                      </a>
                      <button
                        type="button"
                        onClick={() => goTo(TOTAL_SCENES - 1)}
                        className="si-ghost inline-flex h-11 items-center px-4 text-sm"
                      >
                        {messages.heroCtaSecondary}
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>

          {/* 左底：固定 3 行 1px 规格区（最后一幕自动变为 3 个开源直链） */}
          <div
            className="relative hidden h-[144px] flex-none overflow-hidden border-t md:block"
            style={{ borderColor: "var(--si-line)" }}
          >
            {messages.slides.map((slide, index) => (
              <div
                key={index}
                className={`slot-layer slot-specs grid h-full grid-rows-3 divide-y ${slotStateClass(index, current)}`}
                style={{ borderColor: "var(--si-line)" }}
                aria-hidden={current !== index}
              >
                {slide.specs.map((spec, specIdx) => {
                  const isLinkRow = index === TOTAL_SCENES - 1;
                  if (isLinkRow) {
                    return (
                      <a
                        key={spec}
                        href={DOWNLOAD_SPEC_URLS[specIdx]}
                        target="_blank"
                        rel="noreferrer"
                        className="spec-link flex items-center justify-between px-7 text-xs no-underline transition-colors sm:px-10 sm:text-sm lg:px-14"
                        style={{
                          borderColor: "var(--si-line)",
                          color: "var(--si-fg-muted)",
                        }}
                      >
                        <span className="flex items-center gap-3">
                          <span className="si-mono text-xs" style={{ color: "var(--si-fg-faint)" }}>
                            0{specIdx + 1}
                          </span>
                          <span>{spec}</span>
                        </span>
                        <span style={{ color: "var(--si-fg-faint)" }} aria-hidden="true">
                          ↗
                        </span>
                      </a>
                    );
                  }
                  return (
                    <div
                      key={spec}
                      className="flex items-center gap-3 px-7 text-xs sm:px-10 sm:text-sm lg:px-14"
                      style={{
                        borderColor: "var(--si-line)",
                        color: "var(--si-fg-muted)",
                      }}
                    >
                      <span className="si-mono text-xs" style={{ color: "var(--si-fg-faint)" }}>
                        0{specIdx + 1}
                      </span>
                      <span>{spec}</span>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        </section>

        {/* 右 7 列：顶状态条 + 开放式动画舞台 + 贴底 3 格核心数据 */}
        <section
          className="flex min-h-0 flex-1 flex-col justify-between md:col-span-7"
          style={{ background: "var(--si-stage)" }}
        >
          {/* 右顶：动态状态条 + 页码 */}
          <div
            className="flex h-11 flex-none items-center justify-between gap-4 border-b px-6 text-xs sm:px-10"
            style={{ borderColor: "var(--si-line)" }}
          >
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <span
                className="h-2 w-2 flex-none rounded-full"
                style={{ background: "var(--si-ok)" }}
                aria-hidden="true"
              />
              <div className="relative h-5 flex-1 overflow-hidden">
                {messages.slides.map((slide, index) => (
                  <span
                    key={index}
                    className={`stage-status-layer flex items-center truncate font-medium ${slotStateClass(index, current)}`}
                    style={{ color: "var(--si-fg-muted)" }}
                    aria-hidden={current !== index}
                  >
                    {slide.stageStatus}
                  </span>
                ))}
              </div>
            </div>

            <div className="flex flex-none items-center gap-3">
              {current === 0 && (
                <button
                  type="button"
                  onClick={() => goTo(1)}
                  className="hidden cursor-pointer items-center gap-1 border-0 bg-transparent p-0 text-xs transition-opacity hover:opacity-80 sm:inline-flex"
                  style={{ color: "var(--si-fg-subtle)" }}
                >
                  <span>{messages.scrollHint}</span>
                  <ChevronDownIcon className="h-3.5 w-3.5" />
                </button>
              )}
              <span
                className="si-mono hidden text-xs sm:inline"
                style={{ color: "var(--si-fg-faint)" }}
              >
                {activeSlide.stageTag}
              </span>
              <span className="si-mono font-medium" style={{ color: "var(--si-fg-subtle)" }}>
                0{current + 1} / 0{TOTAL_SCENES}
              </span>
            </div>
          </div>

          {/* 右中：6 幕开放式动效舞台（零外框、错峰 65ms 丝滑层叠） */}
          <div className="relative min-h-0 flex-1 overflow-hidden">
            {messages.slides.map((_, index) => (
              <div
                key={index}
                className={`slot-layer slot-visual flex items-center justify-center px-6 py-6 sm:px-10 lg:px-14 ${slotStateClass(index, current)}`}
                aria-hidden={current !== index}
              >
                {renderVisual(index)}
              </div>
            ))}
          </div>

          {/* 右底：固定 3 格核心亮点 */}
          <div
            className="grid h-[72px] flex-none grid-cols-3 divide-x border-t"
            style={{ background: "var(--si-bg)", borderColor: "var(--si-line)" }}
          >
            {messages.bottomMetrics.map((metric) => (
              <div
                key={metric.label}
                className="flex flex-col items-center justify-center px-2 text-center"
                style={{ borderColor: "var(--si-line)" }}
              >
                <span
                  className="si-mono text-sm font-semibold tracking-tight sm:text-base"
                  style={{ color: "var(--si-fg)" }}
                >
                  {metric.value}
                </span>
                <span className="mt-0.5 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                  {metric.label}
                </span>
              </div>
            ))}
          </div>
        </section>
      </main>
    </div>
  );
}
