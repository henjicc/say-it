import type { Locale, SiteMessages } from "@site/i18n/messages";
import { REPO_LINKS } from "@site/lib/releases";
import { AppMark, GitHubIcon, MoonIcon, StarIcon, SunIcon } from "./Icons";

export function TopBar({
  messages,
  locale,
  tone,
  stars,
  onToggleLocale,
  onToggleTone,
}: {
  messages: SiteMessages;
  locale: Locale;
  tone: "light" | "dark";
  stars: number | null;
  onToggleLocale: () => void;
  onToggleTone: () => void;
}) {
  const { nav } = messages;
  return (
    <nav className="bar">
      <a className="bar-brand" href="#top">
        <AppMark size="sm" />
        {messages.brand}
      </a>
      <a className="bar-link" href="#use">{nav.use}</a>
      <a className="bar-link" href="#subtitle">{nav.subtitle}</a>
      <a className="bar-link" href="#models">{nav.models}</a>
      <a className="bar-link" href="#download">{nav.download}</a>
      <a className="bar-link bar-end" href={REPO_LINKS.authorHome}>{nav.home}</a>
      <a className="star" href={REPO_LINKS.github} target="_blank" rel="noreferrer">
        <GitHubIcon />
        <span>GitHub</span>
        <em><StarIcon />{stars === null ? "Star" : stars.toLocaleString("en-US")}</em>
      </a>
      <button type="button" className="bar-btn" onClick={onToggleLocale} aria-label={messages.toggleLangLabel}>
        {locale === "zh" ? "EN" : "中文"}
      </button>
      <button type="button" className="bar-btn" onClick={onToggleTone} aria-label={messages.toggleToneLabel} title={messages.toggleToneLabel}>
        {tone === "light" ? <MoonIcon /> : <SunIcon />}
      </button>
    </nav>
  );
}
