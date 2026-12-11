import { useEffect, useState, type CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) {
    em += ch.charCodeAt(0) < 128 ? 0.62 : 1.05;
  }
  return { "--w": `${em.toFixed(2)}em` } as CSSProperties;
}

export function PolishScene({
  messages,
  active,
  localeKey,
}: {
  messages: SiteMessages;
  active: boolean;
  localeKey: string;
}) {
  const { polish } = messages;
  const [sampleIndex, setSampleIndex] = useState(0);

  // 每播完一轮（6.5s）自动平滑切换另一组真实场景（日常沟通 ↔ 代码排障）
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      setSampleIndex((prev) => (prev + 1) % polish.samples.length);
    }, 6500);
    return () => window.clearInterval(timer);
  }, [active, polish.samples.length]);

  const sample = polish.samples[sampleIndex % polish.samples.length];

  return (
    <>
      <div className="stagger-1 mb-9 text-center">
        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{polish.title}</h2>
        <p className="mt-3 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {polish.subtitle}
        </p>
      </div>

      <div
        key={`${localeKey}-${sampleIndex}`}
        className="stagger-2 relative flex h-[290px] w-full max-w-4xl flex-col items-center justify-center rounded-[12px] border px-6 sm:h-[320px] sm:px-12"
        style={{
          background: "var(--si-stage)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        <div
          className="p-ctx absolute top-6 inline-flex flex-wrap items-center justify-center gap-2 rounded-[6px] border px-3 py-1.5 text-xs"
          style={{
            background: "var(--si-overlay)",
            borderColor: "var(--si-accent-border)",
            color: "var(--si-fg-muted)",
          }}
        >
          <span
            className="h-1.5 w-1.5 rounded-full"
            style={{ background: "var(--si-accent)" }}
            aria-hidden="true"
          />
          <span>{polish.contextPrefix}</span>
          {sample.contextTags.map((tag) => (
            <span
              key={tag}
              className="rounded-[4px] px-1.5 py-0.5 font-medium"
              style={{
                background: "var(--si-accent-soft)",
                color: "var(--si-accent-text)",
              }}
            >
              {tag}
            </span>
          ))}
        </div>

        <div className="w-full overflow-x-auto text-center text-xl font-medium leading-relaxed sm:text-3xl">
          <div className="p-wrap inline-block whitespace-nowrap">
            {sample.parts.map((part, index) => {
              if (typeof part === "string") {
                return <span key={index}>{part}</span>;
              }
              return (
                <span key={index}>
                  <span className={`p-old s${part.slot}`} style={widthEm(part.from)}>
                    {part.from}
                  </span>
                  {part.to && (
                    <span className={`p-new s${part.slot}`} style={widthEm(part.to)}>
                      {part.to}
                    </span>
                  )}
                </span>
              );
            })}
          </div>
        </div>

        {/* 底部极细双样本进度圆点 */}
        <div className="absolute bottom-5 flex items-center gap-2" aria-hidden="true">
          {polish.samples.map((_, idx) => (
            <span
              key={idx}
              className="h-1.5 rounded-full transition-all duration-300"
              style={{
                width: idx === sampleIndex ? "20px" : "6px",
                background: idx === sampleIndex ? "var(--si-accent)" : "var(--si-line-strong)",
              }}
            />
          ))}
        </div>
      </div>
    </>
  );
}
