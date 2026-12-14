import type { Locale, SiteMessages } from "@site/i18n/messages";
import { REPO_LINKS } from "@site/lib/releases";
import { AppMark, ArrowLeftIcon, GitHubIcon, MoonIcon, SunIcon } from "./Icons";

export function TopBar({
  messages,
  version,
  locale,
  tone,
  current,
  total,
  onToggleLocale,
  onToggleTone,
  onGoHome,
  onGoDownload,
}: {
  messages: SiteMessages;
  version: string | null;
  locale: Locale;
  tone: "light" | "dark";
  current: number;
  total: number;
  onToggleLocale: () => void;
  onToggleTone: () => void;
  onGoHome: () => void;
  onGoDownload: () => void;
}) {
  const progressPct = ((current + 1) / total) * 100;

  return (
    <header className="relative z-40 flex-none">
      <div
        className="mx-auto flex h-13 w-full max-w-[1040px] items-center justify-between border-b px-4 sm:h-16 sm:px-10"
        style={{ borderColor: "var(--si-line)" }}
      >
        <div className="flex min-w-0 items-center gap-2 sm:gap-2.5">
          <a
            href={REPO_LINKS.authorHome}
            className="si-home-link -ml-1.5 inline-flex h-8 flex-none items-center gap-1 rounded-[6px] px-1.5 text-xs font-medium no-underline sm:-ml-2 sm:px-2"
            aria-label={messages.backHomeLabel}
            title={messages.backHomeLabel}
          >
            <ArrowLeftIcon className="h-3.5 w-3.5 flex-none" />
            <span className="sm:hidden">{messages.backHomeShort}</span>
            <span className="hidden sm:inline">{messages.backHome}</span>
          </a>

          <span
            className="flex-none text-xs select-none"
            style={{ color: "var(--si-line-strong)" }}
            aria-hidden="true"
          >
            /
          </span>

          <button
            type="button"
            onClick={onGoHome}
            className="flex flex-none cursor-pointer items-center gap-2 border-0 bg-transparent p-0 text-sm font-semibold tracking-tight sm:gap-2.5"
            style={{ color: "var(--si-fg)" }}
          >
            <AppMark size="sm" />
            <span>{messages.brand}</span>
            {version && (
              <span
                className="si-mono hidden rounded-[4px] border px-1.5 py-0.5 text-xs font-normal sm:inline-block"
                style={{ borderColor: "var(--si-line)", color: "var(--si-fg-subtle)" }}
              >
                v{version}
              </span>
            )}
          </button>

          <span
            className="hidden h-3.5 w-[1px] flex-none md:inline-block"
            style={{ background: "var(--si-line-strong)" }}
            aria-hidden="true"
          />
          <span
            className="hidden truncate text-xs md:inline sm:text-[13px]"
            style={{ color: "var(--si-fg-subtle)" }}
          >
            {messages.tagline}
          </span>
        </div>

        <div className="flex items-center gap-1.5 sm:gap-2">
          <button
            type="button"
            onClick={onToggleLocale}
            className="si-ghost flex h-8 items-center justify-center px-2 text-xs font-medium sm:px-2.5"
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
            className="si-btn inline-flex h-8 items-center px-3 text-xs font-medium sm:px-3.5"
          >
            {messages.navDownload}
          </button>
        </div>
      </div>

      {/* 手机端隐藏底栏，改在顶栏底边显示极细 2px 进度线，零额外占高 */}
      <div
        className="pointer-events-none absolute inset-x-0 bottom-0 h-[2px] overflow-hidden md:hidden"
        aria-hidden="true"
      >
        <div
          className="h-full transition-[width] duration-300 ease-out"
          style={{ width: `${progressPct.toFixed(2)}%`, background: "var(--si-accent)" }}
        />
      </div>
    </header>
  );
}
