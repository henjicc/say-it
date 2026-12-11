import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SceneInfoColumn } from "@site/components/SceneInfoColumn";

const WAVE_HEIGHTS = Array.from({ length: 60 }, (_, i) => {
  const value = Math.abs(Math.sin(i * 0.36) * 22 + Math.cos(i * 1.08) * 10);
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
  const { media } = messages;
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
  const currentLine = media.lines[activeIndex % media.lines.length];
  const passedBars = Math.floor(progress * WAVE_HEIGHTS.length);

  return (
    <div className="split-shell">
      <SceneInfoColumn
        eyebrow={media.eyebrow}
        title={media.title}
        subtitle={media.subtitle}
        points={media.points}
      />

      {/* 右栏：直接舒展的深色影院画面 + 无外框波形扫描轨 + 极简时间点 */}
      <div className="stagger-2 open-stage flex flex-col gap-6">
        <div
          className="relative flex h-64 flex-col justify-between overflow-hidden rounded-[12px] border p-6 sm:h-72"
          style={{
            background: "#0D0E12",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow)",
          }}
        >
          <div className="flex items-center justify-between text-xs text-[#8A8A96]">
            <span className="inline-flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-[#EF4444]" aria-hidden="true" />
              {media.liveTag}
            </span>
            <span className="text-[#A1A1AA]">{media.targetTag}</span>
          </div>

          <div
            className="pointer-events-none mx-auto flex w-4/5 items-center justify-center gap-6 opacity-25"
            aria-hidden="true"
          >
            <div className="h-16 w-28 rounded-[6px] bg-[#3F3F46]" />
            <div className="space-y-2.5">
              <div className="h-3 w-36 rounded bg-[#52525B]" />
              <div className="h-3 w-24 rounded bg-[#3F3F46]" />
            </div>
          </div>

          <div
            key={activeIndex}
            className="sub-rise mx-auto w-full rounded-[8px] border border-white/12 bg-[#18181B]/95 px-5 py-3.5 text-center"
          >
            <p className="text-sm font-medium text-[#F4F4F5] sm:text-base">{currentLine.top}</p>
            <p className="mt-1 text-sm font-medium text-[#93C5FD] sm:text-base">
              {currentLine.bottom}
            </p>
          </div>
        </div>

        {/* 裸铺波形轨（无多余外框背景） */}
        <div className="relative flex h-12 items-center" aria-hidden="true">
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

        {/* 三段极简时间轴高亮（无卡片盒） */}
        <div className="grid grid-cols-3 gap-4 pt-1">
          {media.cues.map((cue, index) => {
            const isCurrent = index === activeIndex;
            return (
              <div
                key={cue.time}
                className="border-t-2 pt-2.5 text-xs transition-colors duration-200 sm:text-sm"
                style={{ borderColor: isCurrent ? "var(--si-accent)" : "var(--si-line)" }}
              >
                <div
                  className="si-mono text-xs"
                  style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-faint)" }}
                >
                  {cue.time}
                </div>
                <div
                  className="mt-1 font-medium"
                  style={{ color: isCurrent ? "var(--si-fg)" : "var(--si-fg-subtle)" }}
                >
                  {cue.text}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
