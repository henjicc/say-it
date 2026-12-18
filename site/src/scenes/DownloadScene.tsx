import type { SiteMessages } from "@site/i18n/messages";
import type { DownloadLinks } from "@site/lib/releases";
import { AppMark, AppleIcon, DownloadIcon, WindowsIcon } from "@site/components/Icons";

export function DownloadScene({
  messages,
  version,
  links,
  platform,
}: {
  messages: SiteMessages;
  version: string | null;
  links: DownloadLinks;
  platform: "mac" | "win";
}) {
  const slide = messages.slides[8];
  const demo = messages.downloadDemo;

  const items = [
    {
      key: "win",
      icon: <WindowsIcon className="h-6 w-6" />,
      name: demo.winName,
      meta: version ? `${demo.winMeta} · v${version}` : demo.winMeta,
      asset: links.windows,
      primary: platform === "win",
    },
    {
      key: "mac-arm",
      icon: <AppleIcon className="h-6 w-6" />,
      name: demo.macArmName,
      meta: version ? `${demo.macArmMeta} · v${version}` : demo.macArmMeta,
      asset: links.macArm,
      primary: platform === "mac",
    },
  ];

  return (
    <div className="mx-auto flex w-full max-w-[920px] flex-col items-center text-center">
      <div className="scene-copy flex w-full flex-col items-center">
        <AppMark size="lg" />
        <h2
          className="mt-4 text-[clamp(1.75rem,6.2vw,3.5rem)] font-semibold tracking-tight sm:mt-6 sm:whitespace-nowrap"
          style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
        >
          {slide.title}
        </h2>
        <p
          className="mt-2.5 max-w-[900px] text-sm sm:mt-4 sm:text-xl"
          style={{ color: "var(--si-fg-muted)", textWrap: "balance" }}
        >
          {slide.subtitle}
        </p>
      </div>

      <div className="scene-visual mt-6 grid w-full max-w-[540px] grid-cols-1 gap-3 sm:mt-10 sm:grid-cols-2 sm:gap-5">
        {items.map((item) => (
          <div
            key={item.key}
            className="flex flex-row items-center justify-between gap-3 rounded-[12px] border px-4 py-4 text-left sm:flex-col sm:p-6 sm:text-center"
            style={{
              background: "var(--si-surface)",
              borderColor: item.primary ? "var(--si-accent-border)" : "var(--si-line-strong)",
              boxShadow: "var(--si-shadow)",
            }}
          >
            <div className="flex min-w-0 items-center gap-3 sm:flex-col sm:gap-0">
              <div
                className="flex h-10 w-10 flex-none items-center justify-center rounded-[8px] border sm:h-11 sm:w-11"
                style={{
                  background: item.primary ? "var(--si-accent-soft)" : "var(--si-bg)",
                  borderColor: item.primary ? "var(--si-accent-border)" : "var(--si-line)",
                  color: item.primary ? "var(--si-accent-text)" : "var(--si-fg)",
                }}
              >
                {item.icon}
              </div>
              <div className="min-w-0">
                <div className="text-sm font-semibold sm:mt-3.5 sm:text-base" style={{ color: "var(--si-fg)" }}>
                  {item.name}
                </div>
                <div className="si-mono mt-0.5 truncate text-xs sm:mt-1" style={{ color: "var(--si-fg-subtle)" }}>
                  {item.meta}
                </div>
              </div>
            </div>

            <div className="flex flex-none flex-col items-end gap-1.5 sm:mt-5 sm:w-full sm:items-center sm:gap-2">
              <a
                href={item.asset.primaryUrl}
                target="_blank"
                rel="noreferrer"
                className={`${item.primary ? "si-btn" : "si-ghost"} inline-flex h-9 items-center justify-center gap-1.5 px-3.5 text-xs font-medium no-underline sm:w-full sm:text-sm`}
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

      <a
        href="https://beian.miit.gov.cn/"
        target="_blank"
        rel="noreferrer"
        className="mt-7 text-[11px] no-underline transition-opacity hover:opacity-85 hover:underline sm:mt-10"
        style={{ color: "var(--si-fg-faint)" }}
      >
        苏ICP备2026104281号-1
      </a>
    </div>
  );
}
