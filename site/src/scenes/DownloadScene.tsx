import { useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { REPO_LINKS, type ReleaseInfo } from "@site/lib/releases";
import { AppleIcon, WindowsIcon } from "@site/components/Icons";

const XATTR_CMD = "xattr -cr /Applications/说吧！.app";

export function DownloadScene({
  messages,
  release,
}: {
  messages: SiteMessages;
  release: ReleaseInfo;
}) {
  const { download } = messages;
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(XATTR_CMD).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    });
  };

  const cards = [
    {
      key: "win",
      icon: <WindowsIcon className="h-6 w-6" />,
      name: download.winName,
      meta: `${download.winMeta} · v${release.version}`,
      asset: release.windows,
      highlight: true,
    },
    {
      key: "mac-arm",
      icon: <AppleIcon className="h-6 w-6" />,
      name: download.macArmName,
      meta: download.macArmMeta,
      asset: release.macArm,
      highlight: false,
    },
    {
      key: "mac-intel",
      icon: <AppleIcon className="h-6 w-6" />,
      name: download.macIntelName,
      meta: download.macIntelMeta,
      asset: release.macIntel,
      highlight: false,
    },
  ];

  return (
    <>
      <div className="stagger-1 flex flex-col items-center text-center">
        {/* 双层离线算力舱进场自动合拢亮双绿灯 */}
        <div
          className="mb-6 flex items-center gap-4 rounded-[12px] border px-6 py-4"
          style={{
            background: "var(--si-stage)",
            borderColor: "var(--si-line)",
            boxShadow: "var(--si-shadow-pop)",
          }}
        >
          <svg className="h-14 w-14 flex-none overflow-visible" viewBox="0 0 96 96" fill="none" aria-hidden="true">
            <g className="chassis-top">
              <rect x="8" y="14" width="80" height="28" rx="8" fill="var(--si-chassis-top)" />
              <rect x="20" y="24" width="24" height="8" rx="4" fill="var(--si-chassis-slot)" />
              <circle className="led-ok" cx="72" cy="28" r="5" fill="var(--si-ok)" />
            </g>
            <g className="chassis-bot">
              <rect x="8" y="54" width="80" height="28" rx="8" fill="var(--si-chassis-bot)" />
              <rect x="20" y="64" width="24" height="8" rx="4" fill="var(--si-chassis-slot)" />
              <circle className="led-ok-2" cx="72" cy="68" r="5" fill="var(--si-ok)" />
            </g>
          </svg>
          <div className="text-left">
            <div className="text-sm font-semibold" style={{ color: "var(--si-fg)" }}>
              {download.offlineTitle}
            </div>
            <div className="mt-0.5 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
              {download.offlineMeta}
            </div>
          </div>
        </div>

        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{download.title}</h2>
        <p className="mt-3 text-xs sm:text-sm" style={{ color: "var(--si-fg-subtle)" }}>
          {download.subtitle}
        </p>
      </div>

      <div className="stagger-2 mt-7 w-full max-w-3xl">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          {cards.map((card) => (
            <div
              key={card.key}
              className="flex flex-col items-center justify-between rounded-[10px] border p-5 text-center"
              style={{
                background: "var(--si-surface)",
                borderColor: card.highlight ? "var(--si-accent-border)" : "var(--si-line)",
                boxShadow: "var(--si-shadow-pop)",
              }}
            >
              <div className="flex flex-col items-center">
                <div style={{ color: "var(--si-fg)" }}>{card.icon}</div>
                <div className="mt-2.5 text-sm font-semibold" style={{ color: "var(--si-fg)" }}>
                  {card.name}
                </div>
                <div className="mt-0.5 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                  {card.meta}
                </div>
              </div>

              <div className="mt-4 flex w-full flex-col gap-1.5">
                <a
                  href={card.asset.primaryUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="si-btn inline-flex h-8 w-full items-center justify-center text-xs font-medium no-underline"
                >
                  {download.mirrorBtn}
                </a>
                <a
                  href={card.asset.githubUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="text-xs no-underline transition-opacity hover:opacity-80"
                  style={{ color: "var(--si-fg-subtle)" }}
                >
                  {download.githubLink}
                </a>
              </div>
            </div>
          ))}
        </div>

        <details className="mt-4 text-center text-xs" style={{ color: "var(--si-fg-subtle)" }}>
          <summary className="cursor-pointer select-none hover:opacity-80">
            {download.macosNoteSummary}
          </summary>
          <div
            className="mt-2 inline-flex flex-wrap items-center justify-center gap-2 rounded-[8px] border px-3 py-2"
            style={{ background: "var(--si-stage)", borderColor: "var(--si-line)" }}
          >
            <span>{download.macosNoteText}</span>
            <code className="si-mono select-text" style={{ color: "var(--si-fg)" }}>
              {XATTR_CMD}
            </code>
            <button type="button" onClick={handleCopy} className="si-ghost h-6 px-2 text-xs">
              {copied ? download.copied : download.copy}
            </button>
          </div>
        </details>
      </div>

      <footer
        className="stagger-3 absolute bottom-5 flex flex-wrap items-center justify-center gap-5 text-xs"
        style={{ color: "var(--si-fg-subtle)" }}
      >
        <span>{download.footerLicense}</span>
        <a
          href={REPO_LINKS.github}
          target="_blank"
          rel="noreferrer"
          className="no-underline hover:opacity-80"
          style={{ color: "inherit" }}
        >
          GitHub
        </a>
        <a
          href={REPO_LINKS.changelog}
          target="_blank"
          rel="noreferrer"
          className="no-underline hover:opacity-80"
          style={{ color: "inherit" }}
        >
          {download.footerChangelog}
        </a>
        <a
          href={REPO_LINKS.plugins}
          target="_blank"
          rel="noreferrer"
          className="no-underline hover:opacity-80"
          style={{ color: "inherit" }}
        >
          {download.footerPlugins}
        </a>
      </footer>
    </>
  );
}
