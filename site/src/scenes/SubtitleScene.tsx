import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

const WAVE_HEIGHTS = Array.from({ length: 64 }, (_, i) => {
  const value = Math.abs(Math.sin(i * 0.36) * 20 + Math.cos(i * 1.08) * 10);
  return 8 + Math.round(value);
});

const LOOP_MS = 9000;

export function SubtitleScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const { subtitle } = messages;
  const [progress, setProgress] = useState(0);

  // 仅在激活幕使用 rAF 匀速推进波形播放头，同步驱动波形染蓝、双语字幕与时间轴高亮
  useEffect(() => {
    if (!active) return;
    let frameId = 0;
    let startTime = performance.now();
    const tick = (now: number) => {
      const elapsed = (now - startTime) % LOOP_MS;
      setProgress(elapsed / LOOP_MS);
      frameId = window.requestAnimationFrame(tick);
    };
    frameId = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(frameId);
  }, [active]);

  const activeIndex = progress < 1 / 3 ? 0 : progress < 2 / 3 ? 1 : 2;
  const currentLine = subtitle.lines[activeIndex % subtitle.lines.length];
  const passedBars = Math.floor(progress * WAVE_HEIGHTS.length);

  return (
    <>
      <div className="stagger-1 mb-8 text-center">
        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{subtitle.title}</h2>
        <p className="mt-3 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {subtitle.subtitle}
        </p>
      </div>

      <div className="stagger-2 flex w-full max-w-3xl flex-col gap-3.5">
        {/* 深色影院画幅 + 实时双语字幕条 */}
        <div
          className="relative flex h-52 flex-col justify-between overflow-hidden rounded-[12px] border p-5"
          style={{
            background: "#0D0E12",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow)",
          }}
        >
          <div className="flex items-center justify-between text-xs text-[#8A8A96]">
            <span className="inline-flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-[#EF4444]" aria-hidden="true" />
              {subtitle.liveTag}
            </span>
            <span className="rounded-[4px] border border-white/10 px-2 py-0.5 text-[#B4B4BE]">
              {subtitle.targetTag}
            </span>
          </div>

          <div className="pointer-events-none mx-auto flex w-3/4 items-center justify-center gap-5 opacity-25" aria-hidden="true">
            <div className="h-14 w-24 rounded-[6px] bg-[#3F3F46]" />
            <div className="space-y-2">
              <div className="h-2.5 w-36 rounded bg-[#52525B]" />
              <div className="h-2.5 w-24 rounded bg-[#3F3F46]" />
            </div>
          </div>

          <div
            key={activeIndex}
            className="sub-rise mx-auto w-full max-w-xl rounded-[8px] border border-white/12 bg-[#18181B]/95 px-5 py-3 text-center"
          >
            <p className="text-xs font-medium text-[#F4F4F5] sm:text-sm">{currentLine.top}</p>
            <p className="mt-1 text-xs font-medium text-[#93C5FD] sm:text-sm">{currentLine.bottom}</p>
          </div>
        </div>

        {/* 64 柱波形扫描轨：随播放头逐柱染蓝 */}
        <div
          className="relative flex h-14 items-center overflow-hidden rounded-[10px] border px-4"
          style={{ background: "var(--si-stage)", borderColor: "var(--si-line)" }}
          aria-hidden="true"
        >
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

        {/* 3 段同步高亮字幕时间轴 */}
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
          {subtitle.cues.map((cue, index) => {
            const isCurrent = index === activeIndex;
            return (
              <div
                key={cue.time}
                className="rounded-[8px] border px-3 py-2 text-xs transition-colors duration-200"
                style={{
                  background: "var(--si-surface)",
                  borderColor: isCurrent ? "var(--si-accent)" : "var(--si-line)",
                }}
              >
                <div
                  className="si-mono"
                  style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-faint)" }}
                >
                  {cue.time}
                </div>
                <div
                  className="mt-0.5 font-medium"
                  style={{ color: isCurrent ? "var(--si-fg)" : "var(--si-fg-muted)" }}
                >
                  {cue.text}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </>
  );
}
