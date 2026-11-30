import { cn } from "@/lib/cn";

const BARS = [8, 18, 12, 24, 15, 28, 12, 20, 26, 14, 22, 10, 16, 24, 12, 19, 14, 9];

/**
 * 风格 C · 时间轴字幕织帧加载动画：
 * 无卡片底框，直接悬浮在纯净舞台画布上，微缩声波 + 扫过播放头 + 逐块落位的字幕条。
 */
export function TimelineWeaveLoader({
  label,
  className,
}: {
  label?: string;
  className?: string;
}) {
  return (
    <div role="status" className={cn("flex flex-col items-center justify-center gap-5 select-none", className)}>
      <div className="relative w-[264px] space-y-2.5 py-2" aria-hidden>
        <span className="weave-playhead pointer-events-none absolute top-0 bottom-0 w-[1.5px] rounded-full bg-[var(--color-accent)] opacity-70" />
        <div className="flex h-8 items-center justify-between gap-[5px] px-1">
          {BARS.map((height, index) => (
            <span
              key={index}
              className="w-[2.5px] rounded-full"
              style={{
                height,
                background:
                  index % 4 === 1 || index % 5 === 3
                    ? "color-mix(in srgb, var(--color-accent) 70%, transparent)"
                    : "var(--color-line-strong)",
              }}
            />
          ))}
        </div>
        <div className="grid grid-cols-12 gap-1.5 px-0.5">
          <span
            className="weave-block col-span-4 h-[18px] rounded-[4px] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)]"
            style={{ animationDelay: "0s" }}
          />
          <span
            className="weave-block col-span-5 h-[18px] rounded-[4px] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)]"
            style={{ animationDelay: "0.42s" }}
          />
          <span
            className="weave-block col-span-3 h-[18px] rounded-[4px] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)]"
            style={{ animationDelay: "0.84s" }}
          />
        </div>
      </div>
      {label && <p className="text-[13px] text-[var(--color-fg-muted)]">{label}</p>}
    </div>
  );
}
