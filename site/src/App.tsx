import { useCallback, useEffect, useRef, useState } from "react";
import { MESSAGES, type Locale } from "./i18n/messages";
import { persistLocaleChoice, readInitialLocale } from "./i18n/locale";
import {
  DOWNLOAD_LINKS,
  REPO_LINKS,
  type DownloadLinks,
  detectPlatform,
  fetchLatestRelease,
} from "./lib/releases";
import { AppleIcon, GitHubIcon, StarIcon, WindowsIcon } from "./components/Icons";
import { TopBar } from "./components/TopBar";
import { PluginSkillModal } from "./components/PluginSkillModal";
import { AppFeatureDemo } from "./components/AppFeatureDemo";
import { HeroScene } from "./scenes/HeroScene";
import { ModelsScene } from "./scenes/ModelsScene";
import { SpeedScene } from "./scenes/SpeedScene";
import { OnlineModelsScene } from "./scenes/OnlineModelsScene";
import { SubtitleScene } from "./scenes/SubtitleScene";
import { DownloadScene } from "./scenes/DownloadScene";

const TOTAL_SCENES = 9;
const WHEEL_NOTCH_COOLDOWN_MS = 105;
const TRACKPAD_ACTIVE_COOLDOWN_MS = 140;
const TRACKPAD_INERTIA_COOLDOWN_MS = 260;
const TRACKPAD_THRESHOLD = 48;

type Tone = "light" | "dark";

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
  // 首屏初始值与构建期静态预渲染保持一致（zh / light / win），挂载后再同步本地偏好与平台检测，避免水合错位
  const [locale, setLocale] = useState<Locale>("zh");
  const [tone, setTone] = useState<Tone>("light");
  const [platform, setPlatform] = useState<"mac" | "win">("win");
  const [current, setCurrent] = useState(0);
  const [skillModalOpen, setSkillModalOpen] = useState(false);
  const [version, setVersion] = useState<string | null>(null);
  const [downloadLinks, setDownloadLinks] = useState<DownloadLinks>(DOWNLOAD_LINKS);

  const messages = MESSAGES[locale];

  const prefsReadyRef = useRef(false);
  const lastStepTimeRef = useRef(0);
  const wheelAccumRef = useRef(0);
  const wheelPrevAbsRef = useRef(0);
  const wheelResetRef = useRef<number | null>(null);
  const touchStartYRef = useRef<number | null>(null);
  const currentRef = useRef(0);

  useEffect(() => {
    setLocale(readInitialLocale());
    setTone(readInitialTone());
    setPlatform(detectPlatform());
    prefsReadyRef.current = true;
  }, []);

  useEffect(() => {
    currentRef.current = current;
  }, [current]);

  useEffect(() => {
    if (!prefsReadyRef.current) return;
    document.documentElement.dataset.tone = tone;
    try {
      window.localStorage.setItem("sayitSiteTone", tone);
    } catch {
      // 忽略受限存储
    }
  }, [tone]);

  useEffect(() => {
    if (!prefsReadyRef.current) return;
    document.documentElement.lang = locale === "zh" ? "zh-CN" : "en";
    document.title = messages.docTitle;
  }, [locale, messages.docTitle]);

  const handleToggleLocale = useCallback(() => {
    const next: Locale = locale === "zh" ? "en" : "zh";
    setLocale(next);
    persistLocaleChoice(next);
  }, [locale]);

  useEffect(() => {
    const controller = new AbortController();
    void fetchLatestRelease(controller.signal).then((release) => {
      if (!controller.signal.aborted && release) {
        setVersion(release.version);
        setDownloadLinks(release.links);
      }
    });
    return () => controller.abort();
  }, []);

  const goTo = useCallback((target: number) => {
    const clamped = Math.max(0, Math.min(TOTAL_SCENES - 1, target));
    if (clamped === currentRef.current) return;
    currentRef.current = clamped;
    setCurrent(clamped);
  }, []);

  const stepScene = useCallback(
    (delta: 1 | -1, minIntervalMs: number) => {
      const now = performance.now();
      if (now - lastStepTimeRef.current < minIntervalMs) return false;
      const target = currentRef.current + delta;
      if (target < 0 || target >= TOTAL_SCENES) return false;
      lastStepTimeRef.current = now;
      wheelAccumRef.current = 0;
      goTo(target);
      return true;
    },
    [goTo],
  );

  useEffect(() => {
    if (skillModalOpen) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const rawY = event.deltaY;
      if (rawY === 0) return;

      const absY = Math.abs(rawY);
      const direction: 1 | -1 = rawY > 0 ? 1 : -1;

      // 反向滚动立即清空累计值，保证掉头切换零延迟
      if (
        (wheelAccumRef.current > 0 && rawY < 0) ||
        (wheelAccumRef.current < 0 && rawY > 0)
      ) {
        wheelAccumRef.current = 0;
      }

      if (wheelResetRef.current !== null) window.clearTimeout(wheelResetRef.current);
      wheelResetRef.current = window.setTimeout(() => {
        wheelAccumRef.current = 0;
        wheelPrevAbsRef.current = 0;
      }, 150);

      // 鼠标滚轮离散格（deltaMode 非像素或单次步进 >= 80）：支持连续快速滚轮切页
      const isDiscreteWheel = event.deltaMode !== 0 || absY >= 80;
      if (isDiscreteWheel) {
        stepScene(direction, WHEEL_NOTCH_COOLDOWN_MS);
        wheelPrevAbsRef.current = absY;
        return;
      }

      // 触控板高精度滚动：主动加速时可连续快切，惯性衰减尾部自动防误跳
      wheelAccumRef.current += rawY;
      const isAccelerating = absY >= wheelPrevAbsRef.current * 0.85;
      wheelPrevAbsRef.current = absY;

      if (Math.abs(wheelAccumRef.current) >= TRACKPAD_THRESHOLD) {
        const cooldown = isAccelerating
          ? TRACKPAD_ACTIVE_COOLDOWN_MS
          : TRACKPAD_INERTIA_COOLDOWN_MS;
        stepScene(wheelAccumRef.current > 0 ? 1 : -1, cooldown);
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      const targetTag = (event.target as HTMLElement | null)?.tagName;
      const isInteractive =
        targetTag === "BUTTON" || targetTag === "A" || targetTag === "SUMMARY";
      if (event.key === "ArrowDown" || event.key === "PageDown") {
        event.preventDefault();
        stepScene(1, WHEEL_NOTCH_COOLDOWN_MS);
      } else if (event.key === " " && !isInteractive) {
        event.preventDefault();
        stepScene(1, WHEEL_NOTCH_COOLDOWN_MS);
      } else if (event.key === "ArrowUp" || event.key === "PageUp") {
        event.preventDefault();
        stepScene(-1, WHEEL_NOTCH_COOLDOWN_MS);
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
        stepScene(dy > 0 ? 1 : -1, TRACKPAD_ACTIVE_COOLDOWN_MS);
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
      if (wheelResetRef.current !== null) window.clearTimeout(wheelResetRef.current);
    };
  }, [goTo, skillModalOpen, stepScene]);

  const renderVisual = (index: number) => {
    switch (index) {
      case 0:
        return <HeroScene messages={messages} localeKey={locale} active={current === 0} />;
      case 1:
        return <ModelsScene messages={messages} active={current === 1} />;
      case 2:
        return <SpeedScene messages={messages} active={current === 2} />;
      case 3:
        return (
          <OnlineModelsScene
            messages={messages}
            tone={tone}
            active={current === 3}
            onOpenSkillModal={() => setSkillModalOpen(true)}
          />
        );
      case 4:
        return (
          <AppFeatureDemo kind="shake" messages={messages} localeKey={locale} active={current === 4} />
        );
      case 5:
        return (
          <AppFeatureDemo kind="edit" messages={messages} localeKey={locale} active={current === 5} />
        );
      case 6:
        return (
          <AppFeatureDemo kind="ask" messages={messages} localeKey={locale} active={current === 6} />
        );
      default:
        return <SubtitleScene messages={messages} active={current === 7} />;
    }
  };

  return (
    <div className="flex h-dvh w-screen flex-col overflow-hidden select-none">
      {/* 顶栏 */}
      <TopBar
        messages={messages}
        locale={locale}
        tone={tone}
        current={current}
        total={TOTAL_SCENES}
        onToggleLocale={handleToggleLocale}
        onToggleTone={() => setTone((prev) => (prev === "light" ? "dark" : "light"))}
        onGoHome={() => goTo(0)}
      />

      {/* 主舞台：居中上下结构，单行大标题 + 放大清晰的主界面同源精巧动效 */}
      <main className="relative min-h-0 flex-1 touch-none overflow-hidden">
        {messages.slides.map((slide, index) => {
          const isDownload = index === TOTAL_SCENES - 1;
          const HeadingTag = index === 0 ? "h1" : "h2";

          return (
            <section
              key={index}
              className={`scene-layer ${sceneStateClass(index, current)}`}
              aria-hidden={current !== index}
            >
              <div className="mx-auto flex h-full w-full max-w-[1040px] flex-col items-center justify-center px-4 py-3 sm:px-10 sm:py-4">
                {isDownload ? (
                  <>
                    <DownloadScene
                      messages={messages}
                      version={version}
                      links={downloadLinks}
                      platform={platform}
                    />
                    <a
                      href="https://beian.miit.gov.cn/"
                      target="_blank"
                      rel="noreferrer"
                      className="absolute inset-x-0 bottom-3 mx-auto w-fit text-[11px] leading-none no-underline transition-opacity hover:opacity-85 hover:underline sm:bottom-3.5"
                      style={{ color: "var(--si-fg-faint)" }}
                    >
                      苏ICP备2026104281号-2
                    </a>
                  </>
                ) : (
                  <div className="flex w-full flex-col items-center">
                    {/* 上半：大标题 + 副标题（手机端收紧字号与间距，桌面端保持单行大气） */}
                    <div className="scene-copy flex w-full max-w-[920px] flex-col items-center text-center">
                      {index === 0 && (
                        <a
                          href={REPO_LINKS.github}
                          target="_blank"
                          rel="noreferrer"
                          className="si-star-pill mb-3.5 inline-flex items-center gap-2 px-3 py-1 text-xs font-medium no-underline sm:mb-4"
                        >
                          <span className="inline-flex items-center gap-1.5">
                            <GitHubIcon className="h-3.5 w-3.5 flex-none" />
                            <span>{messages.heroBadgeLabel}</span>
                          </span>
                          <span
                            className="h-3 w-[1px] flex-none"
                            style={{ background: "var(--si-line-strong)" }}
                            aria-hidden="true"
                          />
                          <span className="inline-flex items-center gap-1">
                            <span className="inline-flex" style={{ color: "var(--si-star)" }}>
                              <StarIcon className="h-3.5 w-3.5 flex-none" />
                            </span>
                            <span>{messages.heroBadgeCta} ↗</span>
                          </span>
                        </a>
                      )}
                      <HeadingTag
                        className="text-[clamp(1.7rem,6.2vw,3.6rem)] font-semibold tracking-tight sm:whitespace-nowrap"
                        style={{ color: "var(--si-fg)", lineHeight: 1.12, textWrap: "balance" }}
                      >
                        {slide.title}
                      </HeadingTag>

                      <p
                        className="mt-2.5 max-w-[900px] text-sm leading-relaxed sm:mt-4 sm:text-xl"
                        style={{ color: "var(--si-fg-muted)", textWrap: "balance" }}
                      >
                        {slide.subtitle}
                      </p>

                      {index === 0 && (
                        <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5 sm:mt-6 sm:gap-3">
                          <a
                            href={downloadLinks.windows.primaryUrl}
                            target="_blank"
                            rel="noreferrer"
                            className={`${platform === "win" ? "si-btn" : "si-ghost"} inline-flex h-10 items-center gap-2 px-4 text-xs font-medium no-underline sm:h-11 sm:px-5 sm:text-sm`}
                          >
                            <WindowsIcon className="h-4 w-4" />
                            <span>{messages.heroCtaWin}</span>
                          </a>
                          <a
                            href={downloadLinks.macArm.primaryUrl}
                            target="_blank"
                            rel="noreferrer"
                            className={`${platform === "mac" ? "si-btn" : "si-ghost"} inline-flex h-10 items-center gap-2 px-4 text-xs font-medium no-underline sm:h-11 sm:px-5 sm:text-sm`}
                          >
                            <AppleIcon className="h-4 w-4" />
                            <span>{messages.heroCtaMac}</span>
                          </a>
                        </div>
                      )}
                    </div>

                    {/* 下半：单一动效舞台 */}
                    <div className="scene-visual mt-6 flex w-full justify-center sm:mt-11">
                      {renderVisual(index)}
                    </div>
                  </div>
                )}
              </div>
            </section>
          );
        })}
      </main>

      {/* 底栏：仅桌面端展示 9 幕章节切换，手机端隐藏释放宝贵纵向空间 */}
      <footer className="z-40 hidden flex-none md:block">
        <nav
          className="relative mx-auto grid h-15 w-full max-w-[1040px] grid-cols-9 border-t px-4 sm:px-10"
          style={{ borderColor: "var(--si-line)" }}
          aria-label="Chapters"
        >
          <div className="pointer-events-none absolute inset-x-4 -top-[1px] h-[2px] sm:inset-x-10">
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
      {/* 极简插件开发 Skill 下载悬浮窗 */}
      <PluginSkillModal
        open={skillModalOpen}
        messages={messages}
        onClose={() => setSkillModalOpen(false)}
      />
    </div>
  );
}
