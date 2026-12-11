import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { ChevronDownIcon, DownloadIcon, SendArrowIcon } from "@site/components/Icons";

const CAP_WAVE = [8, 14, 20, 12, 24, 16, 28, 20, 14, 26, 16, 10, 7];
const CAP_FADE = [0.36, 0.5, 0.64, 0.78, 0.9];

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) {
    em += ch.charCodeAt(0) < 128 ? 0.6 : 1.04;
  }
  return { "--w": `${em.toFixed(2)}em` } as CSSProperties;
}

export function HeroScene({
  messages,
  platform,
  localeKey,
  onGoNext,
  onGoDownload,
}: {
  messages: SiteMessages;
  platform: "mac" | "win";
  localeKey: string;
  onGoNext: () => void;
  onGoDownload: () => void;
}) {
  const { hero } = messages;
  const { demo } = hero;
  const rawChars = Array.from(demo.rawSay);
  const charStep = rawChars.length > 1 ? (36 - 14) / (rawChars.length - 1) : 0;

  return (
    <>
      <div className="split-shell">
        {/* 左栏：极简大标题 + 一句话优势 + 3 条一行亮点 */}
        <div className="stagger-1 flex flex-col items-start text-left">
          <span
            className="text-xs font-medium tracking-wide"
            style={{ color: "var(--si-accent-text)" }}
          >
            {hero.eyebrow}
          </span>

          <h1
            className="mt-3 text-4xl font-semibold tracking-tight sm:text-6xl lg:text-[64px]"
            style={{ color: "var(--si-fg)", lineHeight: 1.08 }}
          >
            {hero.title}
          </h1>

          <p
            className="mt-5 text-base leading-relaxed sm:text-lg"
            style={{ color: "var(--si-fg-muted)" }}
          >
            {hero.subtitle}
          </p>

          <ul className="mt-7 space-y-3">
            {hero.points.map((point) => (
              <li
                key={point}
                className="flex items-center gap-3 text-sm sm:text-[15px]"
                style={{ color: "var(--si-fg-subtle)" }}
              >
                <span
                  className="h-1.5 w-1.5 flex-none rounded-full"
                  style={{ background: "var(--si-accent)" }}
                  aria-hidden="true"
                />
                <span>{point}</span>
              </li>
            ))}
          </ul>

          <div className="mt-9 flex flex-wrap items-center gap-3.5">
            <button
              type="button"
              onClick={onGoDownload}
              className="si-btn inline-flex h-11 items-center gap-2 px-6 text-sm font-medium"
            >
              <DownloadIcon />
              <span>{platform === "mac" ? hero.downloadMac : hero.downloadWin}</span>
            </button>
            <button
              type="button"
              onClick={onGoNext}
              className="si-ghost inline-flex h-11 items-center px-5 text-sm"
            >
              {messages.navExplore}
            </button>
          </div>
        </div>

        {/* 右栏：彻底无外层方框！真实组件直接通透悬浮在纯净画布上 */}
        <div
          key={localeKey}
          className="stagger-2 open-stage hero-flow flex flex-col gap-10 py-4"
        >
          {/* 1. 目标输入框（放大比例、通透浮立） */}
          <div
            className="hf-input-box flex h-16 items-center gap-3 rounded-[10px] border pl-5 pr-2"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow)",
            }}
          >
            <div className="relative flex flex-1 items-center overflow-hidden text-base sm:text-lg">
              <span
                className="hf-placeholder pointer-events-none absolute left-0 text-sm sm:text-base"
                style={{ color: "var(--si-fg-faint)" }}
              >
                {demo.placeholder}
              </span>
              <span className="hf-out font-medium" style={{ color: "var(--si-fg)" }}>
                {demo.finalText}
              </span>
              <span className="fd-caret" />
            </div>
            <div className="hf-send flex h-11 w-11 flex-none items-center justify-center rounded-[7px]">
              <SendArrowIcon className="h-4 w-4" />
            </div>
          </div>

          {/* 2. 中央悬浮识别 + 润色动态气泡 */}
          <div className="flex flex-col items-center">
            <div
              className="hf-ctx mb-3 inline-flex items-center gap-2 rounded-full border px-3.5 py-1 text-xs font-medium"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-accent-border)",
                color: "var(--si-accent-text)",
              }}
            >
              <span
                className="h-1.5 w-1.5 rounded-full"
                style={{ background: "var(--si-accent)" }}
                aria-hidden="true"
              />
              {demo.contextTag}
            </div>

            <div
              className="hf-mid relative flex min-h-[76px] w-full items-center justify-center rounded-[12px] border px-6 py-4 text-center text-base font-medium sm:text-xl"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-line-strong)",
                boxShadow: "var(--si-shadow-pop)",
              }}
            >
              <div className="hf-raw-layer absolute inset-0 flex items-center justify-center overflow-hidden px-6 whitespace-nowrap">
                {rawChars.map((ch, i) => (
                  <span
                    key={i}
                    className="hf-ch"
                    style={{ animationDelay: `${((14 + i * charStep) / 100 * 10).toFixed(2)}s` }}
                  >
                    {ch}
                  </span>
                ))}
              </div>

              <div className="hf-edit-layer overflow-hidden whitespace-nowrap">
                {demo.polishParts.map((part, idx) => {
                  if (typeof part === "string") return <span key={idx}>{part}</span>;
                  return (
                    <span key={idx}>
                      <span className={`hf-del s${part.slot}`} style={widthEm(part.from)}>
                        {part.from}
                      </span>
                      {part.to && (
                        <span className={`hf-ins s${part.slot}`} style={widthEm(part.to)}>
                          {part.to}
                        </span>
                      )}
                    </span>
                  );
                })}
              </div>
            </div>
          </div>

          {/* 3. 底部物理键帽 + 居中原生悬浮胶囊 */}
          <div className="flex items-center justify-between px-2">
            <div
              className="hf-key si-mono inline-flex h-10 items-center rounded-[6px] border px-4 text-xs font-medium sm:text-sm"
              style={{ borderBottomWidth: 3, boxShadow: "var(--si-shadow-pop)" }}
            >
              {demo.keyLabel}
            </div>

            <div
              className="hf-cap relative flex h-11 items-center justify-center overflow-hidden rounded-full border"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-line-strong)",
                boxShadow: "var(--si-shadow-pop)",
              }}
            >
              <div className="hf-cap-wave absolute inset-0 flex items-center justify-center gap-[4px]">
                {CAP_WAVE.map((h, i) => (
                  <i key={i} style={{ height: h, opacity: CAP_FADE[i] ?? 1 }} />
                ))}
              </div>
              <div className="hf-cap-dots absolute inset-0 flex items-center justify-center gap-[6px]">
                {Array.from({ length: 5 }, (_, i) => (
                  <i key={i} />
                ))}
              </div>
            </div>

            <div className="w-[92px]" aria-hidden="true" />
          </div>

          {/* 4. 极简 4 步无边框进度指示 */}
          <div
            className="flex flex-wrap items-center justify-between gap-3 pt-2 text-xs sm:text-sm"
            style={{ color: "var(--si-fg-faint)" }}
          >
            {demo.steps.map((step, index) => (
              <span key={step} className={`hfs-${index + 1} inline-flex items-center gap-2`}>
                <b className="inline-flex h-5 w-5 items-center justify-center rounded-full text-xs font-semibold">
                  {index + 1}
                </b>
                {step}
              </span>
            ))}
          </div>
        </div>
      </div>

      <button
        type="button"
        onClick={onGoNext}
        className="hint-bob absolute bottom-6 flex cursor-pointer items-center gap-1 border-0 bg-transparent text-xs"
        style={{ color: "var(--si-fg-subtle)" }}
      >
        <span>{messages.scrollHint}</span>
        <ChevronDownIcon className="h-3.5 w-3.5" />
      </button>
    </>
  );
}
