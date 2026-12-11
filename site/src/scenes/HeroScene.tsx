import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { AppMark, ChevronDownIcon, DownloadIcon } from "@site/components/Icons";

const HERO_BARS: ReadonlyArray<{ h: number; d: string; delay: string; opacity: number }> = [
  { h: 8, d: "0.94s", delay: "-0.12s", opacity: 0.34 },
  { h: 14, d: "0.78s", delay: "-0.34s", opacity: 0.48 },
  { h: 21, d: "0.86s", delay: "-0.56s", opacity: 0.64 },
  { h: 13, d: "0.72s", delay: "-0.22s", opacity: 0.8 },
  { h: 26, d: "0.90s", delay: "-0.68s", opacity: 0.94 },
  { h: 19, d: "0.74s", delay: "-0.18s", opacity: 1 },
  { h: 31, d: "0.82s", delay: "-0.46s", opacity: 1 },
  { h: 23, d: "0.68s", delay: "-0.30s", opacity: 1 },
  { h: 29, d: "0.92s", delay: "-0.60s", opacity: 1 },
  { h: 17, d: "0.76s", delay: "-0.08s", opacity: 1 },
  { h: 24, d: "0.84s", delay: "-0.42s", opacity: 0.94 },
  { h: 15, d: "0.70s", delay: "-0.26s", opacity: 0.8 },
  { h: 20, d: "0.88s", delay: "-0.52s", opacity: 0.64 },
  { h: 12, d: "0.76s", delay: "-0.14s", opacity: 0.48 },
  { h: 8, d: "0.96s", delay: "-0.38s", opacity: 0.34 },
];

export function HeroScene({
  messages,
  platform,
  onGoNext,
  onGoDownload,
}: {
  messages: SiteMessages;
  platform: "mac" | "win";
  onGoNext: () => void;
  onGoDownload: () => void;
}) {
  return (
    <>
      <div className="stagger-1 flex flex-col items-center text-center">
        <div className="mb-7">
          <AppMark size="lg" />
        </div>
        <h1
          className="text-4xl font-semibold tracking-tight sm:text-6xl"
          style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
        >
          {messages.hero.title}
        </h1>
        <p className="mt-4 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {messages.hero.subtitle}
        </p>
      </div>

      <div className="stagger-2 mt-10 flex flex-col items-center gap-8">
        <div
          className="relative flex h-14 items-center gap-4 rounded-full border px-7"
          style={{
            background: "var(--si-overlay)",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow)",
          }}
        >
          <span className="capsule-halo" aria-hidden="true" />
          <span
            className="h-2.5 w-2.5 flex-none rounded-full"
            style={{ background: "var(--si-rec)" }}
            aria-hidden="true"
          />
          <div className="flex h-8 items-center gap-[5px]" aria-hidden="true">
            {HERO_BARS.map((bar, index) => (
              <i
                key={index}
                className="hero-bar block"
                style={
                  {
                    height: `${bar.h}px`,
                    opacity: bar.opacity,
                    "--d": bar.d,
                    "--delay": bar.delay,
                  } as CSSProperties
                }
              />
            ))}
          </div>
        </div>

        <div className="stagger-3 flex flex-wrap items-center justify-center gap-3">
          <button
            type="button"
            onClick={onGoDownload}
            className="si-btn inline-flex h-10 items-center gap-2 px-6 text-sm font-medium"
          >
            <DownloadIcon />
            <span>{platform === "mac" ? messages.hero.downloadMac : messages.hero.downloadWin}</span>
          </button>
          <button
            type="button"
            onClick={onGoNext}
            className="si-ghost inline-flex h-10 items-center px-4 text-sm"
          >
            {messages.navHowItWorks}
          </button>
        </div>
      </div>

      <button
        type="button"
        onClick={onGoNext}
        className="hint-bob absolute bottom-6 flex cursor-pointer flex-col items-center gap-1 border-0 bg-transparent text-xs"
        style={{ color: "var(--si-fg-subtle)" }}
      >
        <span>{messages.scrollHint}</span>
        <ChevronDownIcon />
      </button>
    </>
  );
}
