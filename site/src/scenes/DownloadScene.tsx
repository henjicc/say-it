import { useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { REPO_LINKS, type ReleaseInfo } from "@site/lib/releases";
import { AppMark, AppleIcon, DownloadIcon, WindowsIcon } from "@site/components/Icons";

const XATTR_CMD = "xattr -cr /Applications/说吧！.app";

export function DownloadScene({
  messages,
  release,
  platform,
}: {
  messages: SiteMessages;
  release: ReleaseInfo;
  platform: "mac" | "win";
}) {
  const slide = messages.slides[5];
  const demo = messages.downloadDemo;
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(XATTR_CMD).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    });
  };

  const items = [
    {
      key: "win",
      icon: <WindowsIcon className="h-6 w-6" />,
      name: demo.winName,
      meta: `${demo.winMeta} · v${release.version}`,
      asset: release.windows,
      primary: platform === "win",
    },
    {
      key: "mac-arm",
      icon: <AppleIcon className="h-6 w-6" />,
      name: demo.macArmName,
      meta: demo.macArmMeta,
      asset: release.macArm,
      primary: platform === "mac",
    },
    {
      key: "mac-intel",
      icon: <AppleIcon className="h-6 w-6" />,
      name: demo.macIntelName,
      meta: demo.macIntelMeta,
      asset: release.macIntel,
      primary: false,
    },
  ];

  const links = [
    { label: slide.specs[0], href: REPO_LINKS.github },
    { label: slide.specs[1], href: REPO_LINKS.changelog },
    { label: slide.specs[2], href: REPO_LINKS.plugins },
  ];

  return (
    <div className="mx-auto flex w-full max-w-[880px] flex-col items-center text-center">
      <div className="scene-copy flex flex-col items-center">
        <AppMark size="lg" />
        <span
          className="mt-5 text-xs font-medium tracking-wide"
          style={{ color: "var(--si-accent-text)" }}
        >
          {slide.eyebrow}
        </span>
        <h2
          className="mt-2.5 text-3xl font-semibold tracking-tight sm:text-5xl"
          style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
        >
          {slide.title}
        </h2>
        <p className="mt-3 max-w-md text-sm sm:text-base" style={{ color: "var(--si-fg-muted)" }}>
          {slide.subtitle}
        </p>
      </div>

      <div className="scene-visual mt-9 w-full">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          {items.map((item) => (
            <div
              key={item.key}
              className="flex flex-col items-center justify-between rounded-[12px] border p-6 text-center"
              style={{
                background: "var(--si-surface)",
                borderColor: item.primary ? "var(--si-accent-border)" : "var(--si-line-strong)",
                boxShadow: "var(--si-shadow)",
              }}
            >
              <div className="flex flex-col items-center">
                <div
                  className="flex h-11 w-11 items-center justify-center rounded-[8px] border"
                  style={{
                    background: item.primary ? "var(--si-accent-soft)" : "var(--si-bg)",
                    borderColor: item.primary ? "var(--si-accent-border)" : "var(--si-line)",
                    color: item.primary ? "var(--si-accent-text)" : "var(--si-fg)",
                  }}
                >
                  {item.icon}
                </div>
                <div className="mt-3.5 text-sm font-semibold sm:text-base" style={{ color: "var(--si-fg)" }}>
                  {item.name}
                </div>
                <div className="si-mono mt-1 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                  {item.meta}
                </div>
              </div>

              <div className="mt-5 flex w-full flex-col gap-2">
                <a
                  href={item.asset.primaryUrl}
                  target="_blank"
                  rel="noreferrer"
                  className={`${item.primary ? "si-btn" : "si-ghost"} inline-flex h-9 w-full items-center justify-center gap-1.5 text-xs font-medium no-underline`}
                >
                  <DownloadIcon className="h-3.5 w-3.5" />
                  <span>{demo.mirrorBtn}</span>
                </a>
                <a
                  href={item.asset.githubUrl}
                  target="_blank"
                  rel="noreferrer"
                  className="text-xs no-underline transition-opacity hover:opacity-80"
                  style={{ color: "var(--si-fg-subtle)" }}
                >
                  {demo.githubLink}
                </a>
              </div>
            </div>
          ))}
        </div>

        {/* macOS 首次打开提示 + 极简开源外链 */}
        <div className="mt-5 flex flex-col items-center gap-3">
          <details className="text-xs" style={{ color: "var(--si-fg-subtle)" }}>
            <summary className="cursor-pointer select-none hover:opacity-80">
              {demo.macosNoteSummary}
            </summary>
            <div
              className="mt-2.5 inline-flex flex-wrap items-center justify-center gap-2 rounded-[8px] border px-3.5 py-2"
              style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
            >
              <span>{demo.macosNoteText}</span>
              <code className="si-mono select-text" style={{ color: "var(--si-fg)" }}>
                {XATTR_CMD}
              </code>
              <button type="button" onClick={handleCopy} className="si-ghost h-6 px-2 text-xs">
                {copied ? demo.copied : demo.copy}
              </button>
            </div>
          </details>

          <div
            className="flex flex-wrap items-center justify-center gap-5 text-xs"
            style={{ color: "var(--si-fg-subtle)" }}
          >
            {links.map((link) => (
              <a
                key={link.href}
                href={link.href}
                target="_blank"
                rel="noreferrer"
                className="no-underline transition-opacity hover:opacity-80"
                style={{ color: "inherit" }}
              >
                {link.label} ↗
              </a>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
