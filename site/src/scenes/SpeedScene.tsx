import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

const LOOP_MS = 3800;

function easeOutExpo(t: number): number {
  const x = Math.max(0, Math.min(1, t));
  return x === 1 ? 1 : 1 - Math.pow(2, -10 * x);
}

function easeOutQuart(t: number): number {
  const x = Math.max(0, Math.min(1, t));
  return 1 - Math.pow(1 - x, 4);
}

/**
 * 3.8s 疾速冲刺双轨对比：
 * 去掉一切冗余小字，用爆发式缓动（easeOutExpo）直给「速度感」——
 * 短句说完瞬间啪地一下 0.28s 完成，长段紧随其后高速收尾 1.3s 成文。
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

  // 短句：0.12–0.72s 说话并预整理 → 0.72–0.90s 闪电瞬时定稿（0.18s 视觉爆发完成！）
  const shortSpeak = easeOutQuart((ms - 120) / 600) * 86;
  const shortFinish = easeOutExpo((ms - 720) / 180) * 14;
  const shortDone = ms >= 880 && ms < 3550;
  const shortTimer =
    ms < 720 ? "0.00" : (Math.min(1, easeOutExpo((ms - 720) / 180)) * 0.28).toFixed(2);

  // 长段：0.12–1.30s 说话并预整理 → 1.30–1.92s 高速冲刺收尾
  const longSpeak = easeOutQuart((ms - 120) / 1180) * 74;
  const longFinish = easeOutExpo((ms - 1300) / 620) * 26;
  const longDone = ms >= 1880 && ms < 3550;
  const longTimer =
    ms < 1300 ? "0.00" : (Math.min(1, easeOutExpo((ms - 1300) / 620)) * 1.3).toFixed(1);

  const tracks = [
    {
      key: "short",
      title: demo.shortTitle,
      badge: demo.shortBadge,
      speakPct: shortSpeak,
      splitAt: 86,
      finishPct: shortFinish,
      done: shortDone,
      released: ms >= 720,
      timeText: `${shortTimer}s`,
    },
    {
      key: "long",
      title: demo.longTitle,
      badge: demo.longBadge,
      speakPct: longSpeak,
      splitAt: 74,
      finishPct: longFinish,
      done: longDone,
      released: ms >= 1300,
      timeText: `${longTimer}s`,
    },
  ];

  return (
    <div className="flex w-full max-w-[660px] flex-col gap-4">
      {tracks.map((track) => (
        <div
          key={track.key}
          className="rounded-[12px] border px-6 py-5 transition-all duration-150"
          style={{
            background: "var(--si-surface)",
            borderColor: track.done ? "var(--si-accent-border)" : "var(--si-line)",
            boxShadow: track.done ? "var(--si-shadow)" : "none",
          }}
        >
          {/* 顶行：左大标题 + 右醒目大号计时与完成徽标 */}
          <div className="mb-4 flex items-center justify-between gap-4">
            <span className="text-base font-semibold sm:text-lg" style={{ color: "var(--si-fg)" }}>
              {track.title}
            </span>

            <div className="flex items-center gap-3">
              <span
                className="si-mono text-xl font-semibold tabular-nums transition-colors duration-150 sm:text-2xl"
                style={{
                  color: track.done
                    ? "var(--si-accent-text)"
                    : track.released
                      ? "var(--si-fg)"
                      : "var(--si-fg-faint)",
                }}
              >
                {track.timeText}
              </span>
              <span
                className="rounded-[6px] px-2.5 py-1 text-xs font-medium transition-all duration-150 sm:text-sm"
                style={{
                  background: track.done ? "var(--si-accent)" : "var(--si-surface-2)",
                  color: track.done ? "#ffffff" : "var(--si-fg-subtle)",
                  transform: track.done ? "scale(1)" : "scale(0.96)",
                }}
              >
                {track.badge}
              </span>
            </div>
          </div>

          {/* 疾速单轨冲刺条：前段浅蓝边说边算 → 节点松手 → 后段高对比蓝闪电冲刺锁满 */}
          <div
            className="relative h-3.5 w-full overflow-hidden rounded-full"
            style={{ background: "var(--si-surface-2)" }}
          >
            {/* 边说边识别预整理段 */}
            <div
              className="absolute inset-y-0 left-0 rounded-l-full"
              style={{
                width: `${track.speakPct.toFixed(2)}%`,
                background: "var(--si-accent-border)",
              }}
            />

            {/* 松手收尾闪电冲刺段 */}
            <div
              className="absolute inset-y-0 rounded-r-full transition-colors duration-150"
              style={{
                left: `${track.splitAt}%`,
                width: `${track.finishPct.toFixed(2)}%`,
                background: track.done ? "var(--si-accent)" : "var(--si-accent-hover)",
              }}
            />

            {/* 松手分界细刻线 */}
            <div
              className="pointer-events-none absolute inset-y-0 w-[2px]"
              style={{
                left: `${track.splitAt}%`,
                background: "var(--si-surface)",
              }}
              aria-hidden="true"
            />
          </div>
        </div>
      ))}
    </div>
  );
}
