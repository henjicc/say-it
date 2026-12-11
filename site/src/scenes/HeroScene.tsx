import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SendArrowIcon } from "@site/components/Icons";

const CAP_WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const CAP_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];

function charEm(ch: string): string {
  if (ch === " ") return "0.32em";
  return ch.charCodeAt(0) < 128 ? "0.62em" : "1.04em";
}

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) {
    if (ch === " ") em += 0.32;
    else em += ch.charCodeAt(0) < 128 ? 0.62 : 1.04;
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

  // 计算原始语音全部字符总数，让气泡里的字逐字展开、气泡随字数实时变宽，随后无缝原地润色并自适应收紧
  let totalRawChars = 0;
  for (const part of demo.polishParts) {
    totalRawChars += Array.from(typeof part === "string" ? part : part.from).length;
  }
  const stepPct = totalRawChars > 1 ? (36 - 13) / (totalRawChars - 1) : 0;
  let charCursor = 0;

  const renderGrowingChars = (text: string) =>
    Array.from(text).map((ch, i) => {
      const delaySec = (((13 + charCursor * stepPct) / 100) * 10).toFixed(2);
      charCursor += 1;
      return (
        <span
          key={i}
          className="hf-ch-grow"
          style={
            {
              "--cw": charEm(ch),
              animationDelay: `${delaySec}s`,
            } as CSSProperties
          }
        >
          {ch}
        </span>
      );
    });

  return (
    <div key={localeKey} className="fd hero-flow w-full max-w-[440px]">
      <div className="fd-scene" style={{ top: 6 }} aria-hidden="true">
        {/* 1. 与主界面完全一致的 400×42 精致输入框 */}
        <div
          className="fd-input hf-input-box"
          style={{ top: 10, boxShadow: "var(--si-shadow)" }}
        >
          <div className="fd-txt">
            <span className="hf-out font-medium" style={{ color: "var(--si-fg)" }}>
              {demo.finalText}
            </span>
            <span className="fd-caret" />
          </div>
          <span className="fd-send hf-send">
            <SendArrowIcon className="h-3.5 w-3.5" />
          </span>
        </div>

        {/* 2. 真实自适应文本宽度的实时识别 + 润色悬浮气泡（随说话展开、随删改收紧） */}
        <div className="fd-bub" style={{ top: 68 }}>
          <div
            className="hf-bub-inner inline-flex items-center"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
            }}
          >
            {demo.polishParts.map((part, idx) => {
              if (typeof part === "string") {
                return <span key={idx}>{renderGrowingChars(part)}</span>;
              }
              return (
                <span key={idx} className="inline-flex items-center">
                  <span className={`hf-del s${part.slot}`} style={widthEm(part.from)}>
                    {renderGrowingChars(part.from)}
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

        {/* 3. 左下快捷键键帽 */}
        <div
          className="fd-key hf-key si-mono"
          style={{ top: 118, boxShadow: "var(--si-shadow-pop)" }}
        >
          {demo.keyLabel}
        </div>

        {/* 4. 中轴原生 96×32 悬浮听写胶囊 */}
        <div className="fd-capbox" style={{ top: 115 }}>
          <div
            className="fd-cap hf-cap"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
            }}
          >
            <div className="fd-wave hf-cap-wave">
              {CAP_WAVE.map((h, i) => (
                <i key={i} style={{ height: h, opacity: CAP_FADE[i] ?? 1 }} />
              ))}
            </div>
            <div className="fd-dots hf-cap-dots">
              {Array.from({ length: 7 }, (_, i) => (
                <i key={i} />
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
