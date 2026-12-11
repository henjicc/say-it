import type { Locale, SiteMessages } from "@site/i18n/messages";
import { REPO_LINKS } from "@site/lib/releases";
import { AppMark, GitHubIcon, MoonIcon, SunIcon } from "./Icons";

export function TopBar({
  messages,
  version,
  locale,
  tone,
  current,
  onSelectSlide,
  onToggleLocale,
  onToggleTone,
  onGoHome,
  onGoDownload,
}: {
  messages: SiteMessages;
  version: string;
  locale: Locale;
  tone: "light" | "dark";
  current: number;
  onSelectSlide: (index: number) => void;
  onToggleLocale: () => void;
  onToggleTone: () => void;
  onGoHome: () => void;
  onGoDownload: () => void;
}) {
  const total = messages.slides.length;
  const progressPct = ((current + 1) / total) * 100;

  return (
    <header
      className="relative z-40 flex h-14 flex-none items-center justify-between border-b px-6 sm:px-10"
      style={{ background: "var(--si-bg)", borderColor: "var(--si-line)" }}
    >
      {/* 左：品牌标识与版本号 */}
      <button
        type="button"
        onClick={onGoHome}
        className="flex cursor-pointer items-center gap-2.5 border-0 bg-transparent p-0 text-sm font-semibold tracking-tight"
        style={{ color: "var(--si-fg)" }}
      >
        <AppMark size="sm" />
        <span>{messages.brand}</span>
        <span
          className="si-mono rounded-[4px] border px-1.5 py-0.5 text-xs font-normal"
          style={{ borderColor: "var(--si-line)", color: "var(--si-fg-subtle)" }}
        >
          v{version}
        </span>
      </button>

      {/* 中：6 幕交互圆点导航 */}
      <nav
        className="hidden items-center gap-1 md:flex"
        aria-label="Slides"
      >
        {messages.slides.map((slide, index) => (
          <button
            key={slide.eyebrow}
            type="button"
            className="step-dot-btn"
            aria-current={index === current ? "true" : undefined}
            aria-label={`${index + 1}. ${slide.title}`}
            title={slide.title}
            onClick={() => onSelectSlide(index)}
          >
            <span className="step-dot" />
          </button>
        ))}
      </nav>

      {/* 右：语言 / 明暗 / GitHub / 免费下载 */}
      <div className="flex items-center gap-2">
        <button
          type="button"
          onClick={onToggleLocale}
          className="si-ghost flex h-8 items-center justify-center px-2.5 text-xs font-medium"
          aria-label={messages.toggleLangLabel}
          title={messages.toggleLangLabel}
        >
          {locale === "zh" ? "EN" : "中文"}
        </button>

        <button
          type="button"
          onClick={onToggleTone}
          className="si-ghost flex h-8 w-8 items-center justify-center"
          aria-label={messages.toggleToneLabel}
          title={messages.toggleToneLabel}
        >
          {tone === "light" ? <MoonIcon /> : <SunIcon />}
        </button>

        <a
          href={REPO_LINKS.github}
          target="_blank"
          rel="noreferrer"
          className="si-ghost hidden h-8 w-8 items-center justify-center sm:flex"
          aria-label="GitHub"
          title="GitHub"
        >
          <GitHubIcon />
        </a>

        <button
          type="button"
          onClick={onGoDownload}
          className="si-btn inline-flex h-8 items-center px-3.5 text-xs font-medium"
        >
          {messages.navDownload}
        </button>
      </div>

      {/* 顶栏底边 2px 丝滑进度线 */}
      <div
        className="pointer-events-none absolute inset-x-0 -bottom-[1px] h-[2px] overflow-hidden"
        aria-hidden="true"
      >
        <div
          className="top-progress-fill h-full"
          style={{ width: `${progressPct.toFixed(2)}%`, background: "var(--si-accent)" }}
        />
      </div>
    </header>
  );
}
