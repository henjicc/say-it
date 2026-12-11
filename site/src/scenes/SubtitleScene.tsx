import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

const WAVE_HEIGHTS = Array.from({ length: 64 }, (_, i) => {
  const value = Math.abs(Math.sin(i * 0.36) * 20 + Math.cos(i * 1.05) * 9);
  return 7 + Math.round(value);
});

const LOOP_MS = 9000;

export function SubtitleScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const demo = messages.mediaDemo;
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

  const activeIndex = progress < 1 / 3 ? 0 : progress < 2 / 3 ? 1 : 2;
  const currentLine = demo.lines[activeIndex % demo.lines.length];
  const passedBars = Math.floor(progress * WAVE_HEIGHTS.length);

  return (
    <div className="flex w-full max-w-[740px] flex-col gap-5">
      {/* 深色影院实时双语字幕画面 */}
      <div
        className="relative flex h-52 flex-col justify-between overflow-hidden rounded-[12px] border p-5 sm:h-60 sm:p-6"
        style={{
          background: "#0D0E12",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow)",
        }}
      >
        <div className="flex items-center justify-between text-xs text-[#8A8A96]">
          <span className="inline-flex items-center gap-1.5">
            <span className="h-1.5 w-1.5 rounded-full bg-[#EF4444]" aria-hidden="true" />
            {demo.liveTag}
          </span>
          <span className="text-[#A1A1AA]">{demo.targetTag}</span>
        </div>

        <div
          className="pointer-events-none mx-auto flex w-4/5 items-center justify-center gap-6 opacity-25"
          aria-hidden="true"
        >
          <div className="h-14 w-24 rounded-[6px] bg-[#3F3F46]" />
          <div className="space-y-2">
            <div className="h-2.5 w-32 rounded bg-[#52525B]" />
            <div className="h-2.5 w-20 rounded bg-[#3F3F46]" />
          </div>
        </div>

        <div
          key={activeIndex}
          className="sub-rise mx-auto w-full rounded-[8px] border border-white/12 bg-[#18181B]/95 px-5 py-3 text-center"
        >
          <p className="text-sm font-medium text-[#F4F4F5] sm:text-base">{currentLine.top}</p>
          <p className="mt-1 text-sm font-medium text-[#93C5FD] sm:text-base">
            {currentLine.bottom}
          </p>
        </div>
      </div>

      {/* 60fps 波形扫描轨 */}
      <div className="relative flex h-10 items-center" aria-hidden="true">
        <div className="flex h-full w-full items-center gap-[3.5px]">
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

      {/* 三段极简时间轴 */}
      <div className="grid grid-cols-3 gap-4">
        {demo.cues.map((cue, index) => {
          const isCurrent = index === activeIndex;
          return (
            <div
              key={cue.time}
              className="border-t-2 pt-2 text-xs transition-colors duration-200 sm:text-sm"
              style={{ borderColor: isCurrent ? "var(--si-accent)" : "var(--si-line)" }}
            >
              <div
                className="si-mono text-xs"
                style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-faint)" }}
              >
                {cue.time}
              </div>
              <div
                className="mt-0.5 font-medium"
                style={{ color: isCurrent ? "var(--si-fg)" : "var(--si-fg-subtle)" }}
              >
                {cue.text}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
