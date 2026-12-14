import { useRef, useState } from "react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

/** 媒体播放器风格的细轨进度条：点击或拖拽跳转，悬停与拖动时平滑浮现定位圆点。 */
export function PlaybackScrubber({
  value,
  max,
  disabled = false,
  onSeek,
  className,
  ariaLabel,
  ariaValueText,
}: {
  value: number;
  max: number;
  disabled?: boolean;
  onSeek: (nextMs: number) => void;
  className?: string;
  ariaLabel?: string;
  ariaValueText?: string;
}) {
  const t = useT();
  const trackRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);

  const safeMax = Math.max(1, max);
  const clampedValue = clamp(value, 0, safeMax);
  const ratio = disabled || max <= 0 ? 0 : clampedValue / safeMax;
  const percent = `${(ratio * 100).toFixed(3)}%`;

  const seekFromClientX = (clientX: number) => {
    const el = trackRef.current;
    if (!el || disabled || max <= 0) return;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return;
    const nextRatio = clamp((clientX - rect.left) / rect.width, 0, 1);
    onSeek(Math.round(nextRatio * max));
  };

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (disabled || max <= 0 || event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    setDragging(true);
    seekFromClientX(event.clientX);
  };

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    seekFromClientX(event.clientX);
  };

  const stopDragging = () => {
    if (dragging) setDragging(false);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled || max <= 0) return;
    const step = event.shiftKey ? 5000 : 2000;
    if (event.key === "ArrowLeft" || event.key === "ArrowDown") {
      event.preventDefault();
      onSeek(clamp(value - step, 0, max));
    } else if (event.key === "ArrowRight" || event.key === "ArrowUp") {
      event.preventDefault();
      onSeek(clamp(value + step, 0, max));
    } else if (event.key === "Home") {
      event.preventDefault();
      onSeek(0);
    } else if (event.key === "End") {
      event.preventDefault();
      onSeek(max);
    }
  };

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={ariaLabel ?? t("transcription.editor.playbackProgress")}
      aria-disabled={disabled || undefined}
      aria-valuemin={0}
      aria-valuemax={Math.round(max)}
      aria-valuenow={Math.round(clampedValue)}
      aria-valuetext={ariaValueText}
      data-disabled={disabled ? "true" : undefined}
      data-dragging={dragging ? "true" : undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={stopDragging}
      onPointerCancel={stopDragging}
      onKeyDown={onKeyDown}
      className={cn("playback-scrubber", className)}
    >
      <div className="playback-scrubber-track">
        <span className="playback-scrubber-fill" style={{ width: percent }} />
        <span className="playback-scrubber-thumb" style={{ left: percent }} />
      </div>
    </div>
  );
}
