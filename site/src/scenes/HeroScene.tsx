import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SendArrowIcon } from "@site/components/Icons";

const CAP_WAVE = [6, 11, 16, 10, 19, 13, 22, 16, 11, 18, 12, 8, 5];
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
    <div key={localeKey} className="hero-flow flex w-full max-w-[540px] flex-col gap-4">
      {/* 1. 目标输入框：最终干净文稿落入这里 */}
      <div
        className="hf-input-box flex h-12 items-center gap-2.5 rounded-[10px] border pl-4 pr-1.5"
        style={{
          background: "var(--si-surface)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        <div className="relative flex flex-1 items-center overflow-hidden text-sm sm:text-[15px]">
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
        <div className="hf-send flex h-9 w-9 flex-none items-center justify-center rounded-[7px]">
          <SendArrowIcon className="h-3.5 w-3.5" />
        </div>
      </div>

      {/* 2. 中央悬浮识别 + 润色动态气泡 */}
      <div
        className="hf-mid relative flex min-h-[56px] w-full items-center justify-center rounded-[10px] border px-5 py-3 text-center text-sm font-medium sm:text-base"
        style={{
          background: "var(--si-overlay)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow-pop)",
        }}
      >
        <div className="hf-raw-layer absolute inset-0 flex items-center justify-center overflow-hidden px-5 whitespace-nowrap">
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

      {/* 3. 物理键帽 + 居中悬浮胶囊 */}
      <div className="flex items-center justify-between px-2">
        <div
          className="hf-key si-mono inline-flex h-8 items-center rounded-[6px] border px-3 text-xs font-medium"
          style={{ borderBottomWidth: 3, boxShadow: "var(--si-shadow-pop)" }}
        >
          {demo.keyLabel}
        </div>

        <div
          className="hf-cap relative flex h-9 items-center justify-center overflow-hidden rounded-full border"
          style={{
            background: "var(--si-overlay)",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow-pop)",
          }}
        >
          <div className="hf-cap-wave absolute inset-0 flex items-center justify-center gap-[3.5px]">
            {CAP_WAVE.map((h, i) => (
              <i key={i} style={{ height: h, opacity: CAP_FADE[i] ?? 1 }} />
            ))}
          </div>
          <div className="hf-cap-dots absolute inset-0 flex items-center justify-center gap-[5px]">
            {Array.from({ length: 5 }, (_, i) => (
              <i key={i} />
            ))}
          </div>
        </div>

        <div className="w-[74px]" aria-hidden="true" />
      </div>
    </div>
  );
}
