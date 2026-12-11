import type { SiteMessages } from "@site/i18n/messages";
import type { ReleaseInfo } from "@site/lib/releases";
import { AppMark, AppleIcon, DownloadIcon, WindowsIcon } from "@site/components/Icons";

export function DownloadScene({
  messages,
  release,
  platform,
}: {
  messages: SiteMessages;
  release: ReleaseInfo;
  platform: "mac" | "win";
}) {
  const slide = messages.slides[8];
  const demo = messages.downloadDemo;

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
      meta: `${demo.macArmMeta} · v${release.version}`,
      asset: release.macArm,
      primary: platform === "mac",
    },
  ];

  return (
    <div className="mx-auto flex w-full max-w-[920px] flex-col items-center text-center">
      <div className="scene-copy flex w-full flex-col items-center">
        <AppMark size="lg" />
        <h2
          className="mt-6 text-[clamp(2.25rem,4.5vw,3.5rem)] font-semibold tracking-tight sm:whitespace-nowrap"
          style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
        >
          {slide.title}
        </h2>
        <p
          className="mt-4 max-w-[900px] text-base sm:text-xl"
          style={{ color: "var(--si-fg-muted)", textWrap: "balance" }}
        >
          {slide.subtitle}
        </p>
      </div>

      <div className="scene-visual mt-10 grid w-full max-w-[540px] grid-cols-1 gap-5 sm:grid-cols-2">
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
              <div className="mt-3.5 text-base font-semibold" style={{ color: "var(--si-fg)" }}>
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
                className={`${item.primary ? "si-btn" : "si-ghost"} inline-flex h-9 w-full items-center justify-center gap-1.5 text-sm font-medium no-underline`}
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
    </div>
  );
}
