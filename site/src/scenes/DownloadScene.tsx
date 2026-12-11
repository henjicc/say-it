import { useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import type { ReleaseInfo } from "@site/lib/releases";
import { AppleIcon, DownloadIcon, WindowsIcon } from "@site/components/Icons";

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

  return (
    <div className="flex w-full max-w-[640px] flex-col gap-5">
      {/* 三平台瑞士精工水平行卡 */}
      <div
        className="divide-y overflow-hidden rounded-[12px] border"
        style={{
          background: "var(--si-surface)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        {items.map((item) => (
          <div
            key={item.key}
            className="flex flex-wrap items-center justify-between gap-4 px-6 py-5"
            style={{ borderColor: "var(--si-line)" }}
          >
            <div className="flex items-center gap-4">
              <div
                className="flex h-11 w-11 flex-none items-center justify-center rounded-[8px] border"
                style={{
                  background: item.primary ? "var(--si-accent-soft)" : "var(--si-bg)",
                  borderColor: item.primary ? "var(--si-accent-border)" : "var(--si-line)",
                  color: item.primary ? "var(--si-accent-text)" : "var(--si-fg)",
                }}
              >
                {item.icon}
              </div>
              <div>
                <div className="text-sm font-semibold sm:text-base" style={{ color: "var(--si-fg)" }}>
                  {item.name}
                </div>
                <div className="si-mono mt-0.5 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                  {item.meta}
                </div>
              </div>
            </div>

            <div className="flex items-center gap-3">
              <a
                href={item.asset.githubUrl}
                target="_blank"
                rel="noreferrer"
                className="text-xs no-underline transition-opacity hover:opacity-80"
                style={{ color: "var(--si-fg-subtle)" }}
              >
                {demo.githubLink}
              </a>
              <a
                href={item.asset.primaryUrl}
                target="_blank"
                rel="noreferrer"
                className={`${item.primary ? "si-btn" : "si-ghost"} inline-flex h-9 items-center gap-1.5 px-4 text-xs font-medium no-underline`}
              >
                <DownloadIcon className="h-3.5 w-3.5" />
                <span>{demo.mirrorBtn}</span>
              </a>
            </div>
          </div>
        ))}
      </div>

      {/* macOS 首次打开提示（折叠不占位） */}
      <details className="text-xs" style={{ color: "var(--si-fg-subtle)" }}>
        <summary className="cursor-pointer select-none hover:opacity-80">
          {demo.macosNoteSummary}
        </summary>
        <div
          className="mt-2.5 flex flex-wrap items-center gap-2 rounded-[8px] border px-3.5 py-2.5"
          style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
        >
          <span>{demo.macosNoteText}</span>
          <code className="si-mono select-text" style={{ color: "var(--si-fg)" }}>
            {XATTR_CMD}
          </code>
          <button type="button" onClick={handleCopy} className="si-ghost ml-auto h-6 px-2.5 text-xs">
            {copied ? demo.copied : demo.copy}
          </button>
        </div>
      </details>
    </div>
  );
}
