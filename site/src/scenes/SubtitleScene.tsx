import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

const WAVE_HEIGHTS = Array.from({ length: 56 }, (_, i) => {
  const value = Math.abs(Math.sin(i * 0.36) * 16 + Math.cos(i * 1.05) * 7);
  return 5 + Math.round(value);
});

const LOOP_MS = 7800;

export function SubtitleScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const demo = messages.subtitleDemo;
  const [progress, setProgress] = useState(0);

  useEffect(() => {
    if (!active) return;
    let frameId = 0;
    const startTime = performance.now();
    const tick = (now: number) => {
      setProgress(((now - startTime) % LOOP_MS) / LOOP_MS);
      frameId = window.requestAnimationFrame(tick);
    };
    frameId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frameId);
  }, [active]);

  const activeCue = progress < 0.42 ? 0 : progress < 0.72 ? 1 : 2;
  const isProofreadFixed = progress >= 0.18;
  const isExportReady = progress >= 0.78;
  const passedBars = Math.floor(progress * WAVE_HEIGHTS.length);

  return (
    <div className="flex w-full max-w-[660px] flex-col gap-3 sm:gap-4">
      {/* 顶：波形时间轴 + SRT 导出状态 */}
      <div
        className="rounded-[10px] border px-3.5 py-2.5 sm:px-5 sm:py-3.5"
        style={{
          background: "var(--si-surface)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        <div className="mb-2.5 flex items-center justify-between text-xs">
          <span className="si-mono font-medium" style={{ color: "var(--si-fg-muted)" }}>
            {demo.fileLabel}
          </span>
          <span
            className="rounded-[5px] px-2.5 py-0.5 text-xs font-medium transition-colors duration-200"
            style={{
              background: isExportReady ? "var(--si-accent)" : "var(--si-surface-2)",
              color: isExportReady ? "#ffffff" : "var(--si-fg-subtle)",
            }}
          >
            {demo.exportLabel}
          </span>
        </div>

        <div className="relative flex h-7 items-center sm:h-9" aria-hidden="true">
          <div className="flex h-full w-full items-center gap-[3px]">
            {WAVE_HEIGHTS.map((height, index) => (
              <span
                key={index}
                className="flex-1 rounded-full transition-colors duration-100"
                style={{
                  height: `${height}px`,
                  background: index <= passedBars ? "var(--si-accent)" : "var(--si-line-strong)",
                }}
              />
            ))}
          </div>
          <div
            className="pointer-events-none absolute inset-y-0 w-[2px]"
            style={{ left: `${(progress * 100).toFixed(2)}%`, background: "var(--si-accent)" }}
          />
        </div>
      </div>

      {/* 下：3 条时间轴字幕实时校对行 */}
      <div className="flex flex-col gap-2 sm:gap-2.5">
        {demo.cues.map((cue, index) => {
          const isCurrent = index === activeCue;
          return (
            <div
              key={cue.time}
              className="flex items-center gap-3 rounded-[9px] border px-3 py-2 text-xs transition-all duration-200 sm:gap-4 sm:px-4 sm:py-3 sm:text-sm"
              style={{
                background: isCurrent ? "var(--si-surface)" : "transparent",
                borderColor: isCurrent ? "var(--si-accent-border)" : "var(--si-line)",
                boxShadow: isCurrent ? "var(--si-shadow-pop)" : "none",
              }}
            >
              <span
                className="si-mono flex-none text-xs"
                style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-faint)" }}
              >
                {cue.time}
              </span>

              <div className="min-w-0 flex-1 truncate" style={{ color: "var(--si-fg)" }}>
                <span>{cue.before}</span>
                {cue.wrong && cue.fixed && (
                  <>
                    <span
                      className="inline-block transition-all duration-300"
                      style={{
                        textDecoration: isProofreadFixed ? "line-through" : "none",
                        textDecorationColor: "var(--si-rec)",
                        color: isProofreadFixed ? "var(--si-fg-faint)" : "var(--si-fg)",
                        marginRight: isProofreadFixed ? 4 : 0,
                      }}
                    >
                      {cue.wrong}
                    </span>
                    {isProofreadFixed && (
                      <span
                        className="rounded-[4px] px-1 font-semibold"
                        style={{
                          background: "var(--si-accent-soft)",
                          color: "var(--si-accent-text)",
                        }}
                      >
                        {cue.fixed}
                      </span>
                    )}
                  </>
                )}
                {cue.after && <span>{cue.after}</span>}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
