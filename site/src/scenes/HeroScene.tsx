import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SendArrowIcon } from "@site/components/Icons";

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
  localeKey,
}: {
  messages: SiteMessages;
  localeKey: string;
}) {
  const demo = messages.heroDemo;
  const rawChars = Array.from(demo.rawSay);
  const charStep = rawChars.length > 1 ? (36 - 14) / (rawChars.length - 1) : 0;

  return (
    <div key={localeKey} className="hero-flow flex w-full max-w-[680px] flex-col gap-5 sm:gap-6">
      {/* 1. 目标输入框：最终干净文稿落入这里 */}
      <div
        className="hf-input-box flex h-14 items-center gap-3 rounded-[10px] border pl-5 pr-1.5 sm:h-15"
        style={{
          background: "var(--si-surface)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        <div className="relative flex flex-1 items-center overflow-hidden text-sm sm:text-base">
          <span
            className="hf-placeholder pointer-events-none absolute left-0 text-sm"
            style={{ color: "var(--si-fg-faint)" }}
          >
            {demo.placeholder}
          </span>
          <span className="hf-out font-medium" style={{ color: "var(--si-fg)" }}>
            {demo.finalText}
          </span>
          <span className="fd-caret" />
        </div>
        <div className="hf-send flex h-10 w-10 flex-none items-center justify-center rounded-[7px]">
          <SendArrowIcon className="h-4 w-4" />
        </div>
      </div>

      {/* 2. 中央悬浮识别 + 润色实时演进气泡 */}
      <div className="flex flex-col items-center">
        <div
          className="hf-ctx mb-2.5 inline-flex items-center gap-2 rounded-full border px-3 py-0.5 text-xs font-medium"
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
          className="hf-mid relative flex min-h-[68px] w-full items-center justify-center rounded-[12px] border px-6 py-3.5 text-center text-base font-medium sm:min-h-[74px] sm:text-xl"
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
                style={{ animationDelay: `${(((14 + i * charStep) / 100) * 10).toFixed(2)}s` }}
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

      {/* 3. 物理键帽 + 居中原生悬浮胶囊 */}
      <div className="flex items-center justify-between px-2">
        <div
          className="hf-key si-mono inline-flex h-9 items-center rounded-[6px] border px-3.5 text-xs font-medium sm:h-10 sm:px-4 sm:text-sm"
          style={{ borderBottomWidth: 3, boxShadow: "var(--si-shadow-pop)" }}
        >
          {demo.keyLabel}
        </div>

        <div
          className="hf-cap relative flex h-10 items-center justify-center overflow-hidden rounded-full border sm:h-11"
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

        <div className="w-[88px]" aria-hidden="true" />
      </div>

      {/* 4. 极简 4 步进度指示 */}
      <div
        className="flex flex-wrap items-center justify-between gap-3 pt-1 text-xs sm:text-sm"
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
  );
}
