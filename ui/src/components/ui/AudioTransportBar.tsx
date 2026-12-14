import { useMemo, useRef, useState } from "react";
import { Pause, Play, RotateCcw, RotateCw, Volume2, VolumeX } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import type { WaveformColumn } from "@/components/transcription/subtitle-editor/waveform";

const BAR_COUNT = 76;
const SEEK_KEY_STEP_MS = 2000;
const SEEK_SKIP_MS = 5000;

/** 尚未解码出真实波形时用的柔和静态占位轮廓，解码完成后平滑替换为真实波形。 */
const PLACEHOLDER_BARS = Array.from({ length: BAR_COUNT }, (_, i) => {
  const wave = Math.abs(Math.sin(i * 0.35 + 0.6)) * 34 + Math.abs(Math.cos(i * 0.85)) * 16;
  return Math.max(14, Math.min(64, Math.round(16 + wave)));
});

function formatTransportClock(ms: number, showTenths = false): string {
  const safe = Math.max(0, ms);
  const totalSec = Math.floor(safe / 1000);
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;
  const base = hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`
    : `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
  if (!showTenths) return base;
  const tenths = Math.floor((safe % 1000) / 100);
  return `${base}.${tenths}`;
}

function sampleBars(columns: readonly WaveformColumn[]): number[] {
  if (columns.length === 0) return PLACEHOLDER_BARS;
  const out = new Array<number>(BAR_COUNT);
  for (let i = 0; i < BAR_COUNT; i += 1) {
    const start = Math.floor((i * columns.length) / BAR_COUNT);
    const end = Math.max(start + 1, Math.floor(((i + 1) * columns.length) / BAR_COUNT));
    let peak = 0;
    for (let j = start; j < end && j < columns.length; j += 1) {
      const p = Math.max(Math.abs(columns[j].min), Math.abs(columns[j].max));
      if (p > peak) peak = p;
    }
    // 轻微伽马压缩，让轻声段落依然可见且大声段落不顶满。
    const visual = Math.pow(Math.min(1, peak), 0.72);
    out[i] = Math.max(12, Math.min(96, Math.round(12 + visual * 84)));
  }
  return out;
}

export interface AudioTransportBarProps {
  playing: boolean;
  currentMs: number;
  durationMs: number;
  rate: number;
  muted?: boolean;
  disabled?: boolean;
  waveform?: readonly WaveformColumn[];
  waveformLoading?: boolean;
  /** 可选重点标记时刻（毫秒），在波形轨底部显示琥珀色刻度点。 */
  markersMs?: readonly number[];
  showTenths?: boolean;
  onTogglePlay: () => void;
  onSeek: (targetMs: number) => void;
  onCycleRate: () => void;
  onToggleMute?: () => void;
  className?: string;
}

/**
 * 全站统一底部音频波形播放器（64px 贴底通栏）：
 * 供「字幕工具（生成字幕 / 字幕编辑）」与「录音转写」共同使用，统一视觉与交互手感。
 */
export function AudioTransportBar({
  playing,
  currentMs,
  durationMs,
  rate,
  muted = false,
  disabled = false,
  waveform = [],
  waveformLoading = false,
  markersMs = [],
  showTenths = false,
  onTogglePlay,
  onSeek,
  onCycleRate,
  onToggleMute,
  className,
}: AudioTransportBarProps) {
  const t = useT();
  const waveRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState(false);
  const [hoverRatio, setHoverRatio] = useState<number | null>(null);

  const safeMax = Math.max(0, durationMs);
  const clamped = safeMax > 0 ? Math.max(0, Math.min(safeMax, currentMs)) : 0;
  const ratio = safeMax > 0 ? clamped / safeMax : 0;
  const bars = useMemo(() => sampleBars(waveform), [waveform]);
  const activeIndex = safeMax > 0 ? Math.floor(ratio * BAR_COUNT) : -1;
  const scrubberDisabled = safeMax <= 0;

  const ratioFromClientX = (clientX: number) => {
    const rect = waveRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  };

  const seekToClientX = (clientX: number) => {
    if (scrubberDisabled) return;
    onSeek(Math.round(ratioFromClientX(clientX) * safeMax));
  };

  const iconBtn =
    "grid h-7 w-7 flex-none cursor-pointer place-items-center rounded-[var(--radius-sm)] text-[var(--color-fg-muted)] transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] disabled:cursor-not-allowed disabled:opacity-40 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]";

  return (
    <div
      className={cn(
        "flex h-[64px] flex-none items-center gap-3.5 border-t border-[var(--color-line)] bg-[var(--color-bg-stage)]/65 px-5 select-none",
        className,
      )}
    >
      {/* 左区：-5s / 主播放圆钮 / +5s */}
      <div className="flex flex-none items-center gap-1">
        <button
          type="button"
          className={iconBtn}
          disabled={disabled || scrubberDisabled}
          aria-label={t("common.audioTransport.seekBack5s")}
          title={t("common.audioTransport.seekBack5s")}
          onClick={() => onSeek(Math.max(0, clamped - SEEK_SKIP_MS))}
        >
          <span className="relative grid place-items-center">
            <RotateCcw className="h-[15px] w-[15px]" strokeWidth={1.7} aria-hidden />
            <span className="pointer-events-none absolute mt-[1px] text-[7.5px] font-bold leading-none">5</span>
          </span>
        </button>

        <button
          type="button"
          disabled={disabled}
          aria-label={playing ? t("common.audioTransport.pause") : t("common.audioTransport.play")}
          title={playing ? t("common.audioTransport.pauseTitle") : t("common.audioTransport.playTitle")}
          onClick={onTogglePlay}
          className={cn(
            "grid h-[34px] w-[34px] flex-none cursor-pointer place-items-center rounded-full bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)] shadow-[var(--shadow-sm)] transition-transform duration-[var(--dur-fast)] hover:scale-[1.03] active:scale-[0.97] disabled:cursor-not-allowed disabled:opacity-45 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--color-bg)]",
          )}
        >
          {playing ? (
            <Pause className="h-3.5 w-3.5 fill-current" strokeWidth={1.8} aria-hidden />
          ) : (
            <Play className="h-3.5 w-3.5 translate-x-[1px] fill-current" strokeWidth={1.8} aria-hidden />
          )}
        </button>

        <button
          type="button"
          className={iconBtn}
          disabled={disabled || scrubberDisabled}
          aria-label={t("common.audioTransport.seekForward5s")}
          title={t("common.audioTransport.seekForward5s")}
          onClick={() => onSeek(Math.min(safeMax, clamped + SEEK_SKIP_MS))}
        >
          <span className="relative grid place-items-center">
            <RotateCw className="h-[15px] w-[15px]" strokeWidth={1.7} aria-hidden />
            <span className="pointer-events-none absolute mt-[1px] text-[7.5px] font-bold leading-none">5</span>
          </span>
        </button>
      </div>

      {/* 中区：当前时间 + 可拖拽真实波形进度轨 + 总时长 */}
      <div className="flex min-w-0 flex-1 items-center gap-3">
        <span className="w-[48px] flex-none text-right font-mono text-[11.5px] font-medium tabular-nums text-[var(--color-fg)]">
          {formatTransportClock(clamped, showTenths)}
        </span>

        <div
          ref={waveRef}
          role="slider"
          aria-label={t("common.audioTransport.progressAria")}
          aria-valuemin={0}
          aria-valuemax={Math.round(safeMax)}
          aria-valuenow={Math.round(clamped)}
          aria-valuetext={`${formatTransportClock(clamped, showTenths)} / ${formatTransportClock(safeMax, showTenths)}`}
          aria-disabled={scrubberDisabled || undefined}
          tabIndex={scrubberDisabled ? -1 : 0}
          data-dragging={dragging ? "true" : undefined}
          data-disabled={scrubberDisabled ? "true" : undefined}
          className={cn(
            "playback-scrubber relative flex h-[34px] min-w-24 flex-1 items-center rounded-[var(--radius-xs)] focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
            scrubberDisabled ? "cursor-not-allowed opacity-45" : "cursor-pointer",
          )}
          onPointerDown={(event) => {
            if (scrubberDisabled || event.button !== 0) return;
            event.preventDefault();
            event.currentTarget.setPointerCapture?.(event.pointerId);
            setDragging(true);
            seekToClientX(event.clientX);
          }}
          onPointerMove={(event) => {
            if (scrubberDisabled) return;
            const nextRatio = ratioFromClientX(event.clientX);
            setHoverRatio(nextRatio);
            if (dragging) {
              onSeek(Math.round(nextRatio * safeMax));
            }
          }}
          onPointerUp={(event) => {
            if (!dragging) return;
            if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
              event.currentTarget.releasePointerCapture(event.pointerId);
            }
            setDragging(false);
          }}
          onPointerCancel={() => setDragging(false)}
          onPointerLeave={() => {
            if (!dragging) setHoverRatio(null);
          }}
          onKeyDown={(event) => {
            if (scrubberDisabled) return;
            if (event.key === "ArrowLeft") {
              event.preventDefault();
              onSeek(Math.max(0, clamped - SEEK_KEY_STEP_MS));
            } else if (event.key === "ArrowRight") {
              event.preventDefault();
              onSeek(Math.min(safeMax, clamped + SEEK_KEY_STEP_MS));
            } else if (event.key === "Home") {
              event.preventDefault();
              onSeek(0);
            } else if (event.key === "End") {
              event.preventDefault();
              onSeek(safeMax);
            }
          }}
        >
          <div
            className={cn(
              "flex h-[24px] w-full items-center gap-[2px] transition-opacity duration-200",
              waveformLoading && waveform.length === 0 && "opacity-55",
            )}
          >
            {bars.map((heightPct, idx) => (
              <span
                key={idx}
                className="flex-1 rounded-full transition-colors duration-100"
                style={{
                  height: `${heightPct}%`,
                  background:
                    idx <= activeIndex
                      ? "var(--color-accent)"
                      : "color-mix(in srgb, var(--color-fg-faint) 34%, transparent)",
                }}
              />
            ))}
          </div>

          {safeMax > 0 && (
            <span
              aria-hidden
              className="pointer-events-none absolute top-0.5 bottom-0.5 w-[2px] -translate-x-1/2 rounded-full bg-[var(--color-accent)]"
              style={{ left: `${(ratio * 100).toFixed(2)}%` }}
            />
          )}

          {safeMax > 0 && markersMs.map((markerMs, index) => (
            <span
              key={`${markerMs}-${index}`}
              aria-hidden
              className="pointer-events-none absolute -bottom-0.5 h-1.5 w-1.5 -translate-x-1/2 rounded-full bg-[var(--color-warn)]"
              style={{ left: `${(Math.max(0, Math.min(1, markerMs / safeMax)) * 100).toFixed(2)}%` }}
            />
          ))}

          {hoverRatio !== null && safeMax > 0 && (
            <>
              <span
                aria-hidden
                className="pointer-events-none absolute top-0.5 bottom-0.5 w-px bg-[var(--color-fg-subtle)]/55"
                style={{ left: `${(hoverRatio * 100).toFixed(2)}%` }}
              />
              <span
                aria-hidden
                className="pointer-events-none absolute -top-6 -translate-x-1/2 rounded-[var(--radius-xs)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] px-1.5 py-0.5 font-mono text-[10.5px] tabular-nums text-[var(--color-fg)] shadow-[var(--shadow-sm)]"
                style={{ left: `${(hoverRatio * 100).toFixed(2)}%` }}
              >
                {formatTransportClock(hoverRatio * safeMax, showTenths)}
              </span>
            </>
          )}
        </div>

        <span className="w-[48px] flex-none font-mono text-[11.5px] tabular-nums text-[var(--color-fg-subtle)]">
          {formatTransportClock(safeMax, showTenths)}
        </span>
      </div>

      {/* 右区：倍速 + 静音 */}
      <div className="flex flex-none items-center gap-1">
        <button
          type="button"
          disabled={disabled}
          title={t("common.audioTransport.rateTitle")}
          aria-label={t("common.audioTransport.rateAria")}
          onClick={onCycleRate}
          className="h-[26px] min-w-[44px] cursor-pointer rounded-[var(--radius-sm)] px-2 font-mono text-[11.5px] font-medium tabular-nums text-[var(--color-fg-muted)] transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] disabled:cursor-not-allowed disabled:opacity-40 focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
        >
          {rate.toFixed(rate % 1 === 0 ? 1 : 2)}×
        </button>

        {onToggleMute && (
          <button
            type="button"
            disabled={disabled}
            aria-label={muted ? t("common.audioTransport.unmute") : t("common.audioTransport.mute")}
            title={muted ? t("common.audioTransport.unmute") : t("common.audioTransport.mute")}
            onClick={onToggleMute}
            className={iconBtn}
          >
            {muted ? (
              <VolumeX className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            ) : (
              <Volume2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            )}
          </button>
        )}
      </div>
    </div>
  );
}
