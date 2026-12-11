import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

const LOOP_MS = 6800;

function clamp01(value: number): number {
  return Math.max(0, Math.min(1, value));
}

/**
 * 6.8s 双轨并行耗时演示：
 * 上轨（日常短句）：说话 0.25–1.85s，边说边识别与预整理同步推进，松手后仅 0.30s 即定稿落字；
 * 下轨（长段口述）：说话 0.25–3.55s，边说边算，松手后约 1.35s 整段成文。
 */
export function SpeedScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const demo = messages.speedDemo;
  const [ms, setMs] = useState(0);

  useEffect(() => {
    if (!active) return;
    let raf = 0;
    const start = performance.now();
    const tick = (now: number) => {
      setMs((now - start) % LOOP_MS);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, [active]);

  // 上轨：短句（松手时刻 1850ms，定稿时刻 2150ms -> 松手后 0.30s）
  const shortSpeakPct = clamp01((ms - 250) / 1600) * 46;
  const shortPrepPct = clamp01((ms - 450) / 1400) * 46;
  const shortTailPct = clamp01((ms - 1850) / 300) * 9;
  const shortDone = ms >= 2150 && ms < 6500;
  const shortWaitSec =
    ms < 1850 ? 0 : Math.min(0.28, ((ms - 1850) / 300) * 0.28);

  // 下轨：长段（松手时刻 3550ms，定稿时刻 4900ms -> 松手后 1.35s）
  const longSpeakPct = clamp01((ms - 250) / 3300) * 68;
  const longPrepPct = clamp01((ms - 450) / 3100) * 68;
  const longTailPct = clamp01((ms - 3550) / 1350) * 28;
  const longDone = ms >= 4900 && ms < 6500;
  const longWaitSec =
    ms < 3550 ? 0 : Math.min(1.35, ((ms - 3550) / 1350) * 1.35);

  const tracks = [
    {
      key: "short",
      title: demo.shortTitle,
      lengthTag: demo.shortLen,
      badge: demo.shortBadge,
      releaseAtPct: 46,
      speakPct: shortSpeakPct,
      prepPct: shortPrepPct,
      tailPct: shortTailPct,
      done: shortDone,
      released: ms >= 1850,
      waitText: `${shortWaitSec.toFixed(2)}s`,
    },
    {
      key: "long",
      title: demo.longTitle,
      lengthTag: demo.longLen,
      badge: demo.longBadge,
      releaseAtPct: 68,
      speakPct: longSpeakPct,
      prepPct: longPrepPct,
      tailPct: longTailPct,
      done: longDone,
      released: ms >= 3550,
      waitText: `${longWaitSec.toFixed(2)}s`,
    },
  ];

  return (
    <div className="flex w-full max-w-[680px] flex-col gap-3.5">
      {tracks.map((track) => (
        <div
          key={track.key}
          className="rounded-[12px] border px-5 py-4 transition-all duration-200"
          style={{
            background: "var(--si-surface)",
            borderColor: track.done ? "var(--si-accent-border)" : "var(--si-line)",
            boxShadow: track.done ? "var(--si-shadow)" : "none",
          }}
        >
          {/* 顶部：场景标题 + 耗时体验结果 */}
          <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2.5">
              <span className="text-sm font-semibold sm:text-base" style={{ color: "var(--si-fg)" }}>
                {track.title}
              </span>
              <span
                className="rounded-[4px] px-2 py-0.5 text-xs"
                style={{ background: "var(--si-surface-2)", color: "var(--si-fg-subtle)" }}
              >
                {track.lengthTag}
              </span>
            </div>

            <div className="flex items-center gap-2.5 text-xs sm:text-sm">
              <span
                className="si-mono text-xs"
                style={{
                  color: track.done
                    ? "var(--si-ok)"
                    : track.released
                      ? "var(--si-accent-text)"
                      : "var(--si-fg-faint)",
                }}
              >
                {track.released ? `+${track.waitText}` : demo.speakingLabel}
              </span>
              <span
                className="rounded-[5px] px-2.5 py-0.5 text-xs font-medium transition-colors duration-200"
                style={{
                  background: track.done ? "var(--si-accent-soft)" : "var(--si-surface-2)",
                  color: track.done ? "var(--si-accent-text)" : "var(--si-fg-subtle)",
                }}
              >
                {track.badge}
              </span>
            </div>
          </div>

          {/* 中部：并行时间轴（左侧标签列 + 右侧同坐标系进度轨与松手虚线） */}
          <div className="grid grid-cols-[76px_1fr] items-center gap-x-3">
            <div className="flex flex-col gap-2.5 text-left text-xs">
              <span style={{ color: "var(--si-fg-subtle)" }}>{demo.rowSpeak}</span>
              <span className="font-medium" style={{ color: "var(--si-accent-text)" }}>
                {demo.rowProcess}
              </span>
            </div>

            <div className="relative flex flex-col gap-3 py-1">
              {/* 松手时刻垂直虚线锚点：与进度条共享同一 100% 坐标系 */}
              <div
                className="pointer-events-none absolute inset-y-0 z-10 border-l border-dashed transition-opacity duration-200"
                style={{
                  left: `${track.releaseAtPct}%`,
                  borderColor: track.released ? "var(--si-accent)" : "var(--si-line-strong)",
                  opacity: track.released ? 0.85 : 0.45,
                }}
                aria-hidden="true"
              />

              {/* 轨 1：说话录音 */}
              <div
                className="relative h-2.5 w-full overflow-hidden rounded-full"
                style={{ background: "var(--si-surface-2)" }}
              >
                <div
                  className="h-full rounded-full"
                  style={{
                    width: `${track.speakPct.toFixed(2)}%`,
                    background: "var(--si-fg-faint)",
                  }}
                />
              </div>

              {/* 轨 2：识别 + 润色（浅蓝 = 边说边算，深蓝/绿 = 松手收尾） */}
              <div
                className="relative h-2.5 w-full overflow-hidden rounded-full"
                style={{ background: "var(--si-surface-2)" }}
              >
                <div
                  className="absolute inset-y-0 left-0 rounded-l-full"
                  style={{
                    width: `${track.prepPct.toFixed(2)}%`,
                    background: "var(--si-accent-border)",
                  }}
                />
                <div
                  className="absolute inset-y-0 rounded-r-full"
                  style={{
                    left: `${track.releaseAtPct}%`,
                    width: `${track.tailPct.toFixed(2)}%`,
                    background: track.done ? "var(--si-ok)" : "var(--si-accent)",
                  }}
                />
              </div>
            </div>
          </div>
        </div>
      ))}

      {/* 底部极简图例与实测硬件口径 */}
      <div
        className="flex flex-wrap items-center justify-between gap-2 px-1 pt-0.5 text-xs"
        style={{ color: "var(--si-fg-faint)" }}
      >
        <div className="flex items-center gap-4">
          <span className="inline-flex items-center gap-1.5">
            <span
              className="h-2 w-2 rounded-full"
              style={{ background: "var(--si-accent-border)" }}
            />
            {demo.legendParallel}
          </span>
          <span className="inline-flex items-center gap-1.5">
            <span className="h-2 w-2 rounded-full" style={{ background: "var(--si-accent)" }} />
            {demo.legendFinish}
          </span>
        </div>
        <span>{demo.hardwareNote}</span>
      </div>
    </div>
  );
}
