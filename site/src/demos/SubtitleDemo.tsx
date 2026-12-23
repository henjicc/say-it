import { useEffect, useRef, useState } from "react";
import type { SiteMessages, SubtitleCue } from "@site/i18n/messages";
import { prefersReducedMotion, useInView } from "@site/lib/motion";

const BARS = 120;
const LOOP_MS = 11_000;

function barHeight(index: number, cues: readonly SubtitleCue[]): number {
  const at = (index + 0.5) / BARS;
  const cue = cues.find((item) => at >= item.start && at <= item.end);
  if (!cue) return 5;
  const edge = Math.min(1, Math.min(at - cue.start, cue.end - at) / 0.03);
  const voice = Math.abs(Math.sin(index * 0.71) * 0.5 + Math.sin(index * 1.93 + 1) * 0.35 + Math.sin(index * 0.23) * 0.25);
  return 10 + (0.35 + voice * 0.65) * 82 * (0.3 + 0.7 * edge);
}

export function SubtitleDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.subtitleDemo;
  const ref = useRef<HTMLDivElement>(null);
  const inView = useInView(ref, 0.5);
  const [auto, setAuto] = useState(true);
  const [position, setPosition] = useState(0.12);
  const [fixed, setFixed] = useState(false);

  useEffect(() => {
    if (!auto || !inView || prefersReducedMotion()) return;
    let raf = 0;
    let last = performance.now();
    const tick = (now: number) => {
      const delta = (now - last) / LOOP_MS;
      last = now;
      setPosition((prev) => (prev + delta) % 1);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, [auto, inView]);

  const seek = (next: number) => {
    setAuto(false);
    setPosition(next);
  };

  const current = copy.cues.findIndex((cue) => position >= cue.start && position <= cue.end);
  const wordOf = (cue: SubtitleCue) => (fixed ? cue.fixed : cue.wrong);

  return (
    <div className="sub" ref={ref}>
      <div className="sub-screen">
        <span className="sub-file">{copy.fileLabel}</span>
        {current >= 0 && (
          <p>
            {copy.cues[current].before}
            {copy.cues[current].wrong && (
              <button type="button" className={fixed ? "word is-fixed" : "word"} title={copy.fixHint} onClick={() => { setAuto(false); setFixed(!fixed); }}>
                {wordOf(copy.cues[current])}
                {!fixed && <small>{copy.fixHint}</small>}
              </button>
            )}
            {copy.cues[current].after}
          </p>
        )}
      </div>
      <div className="track">
        <div className="track-wave" aria-hidden="true">
          {Array.from({ length: BARS }, (_, index) => (
            <i key={index} className={index / BARS <= position ? "is-past" : ""} style={{ height: `${barHeight(index, copy.cues).toFixed(1)}%` }} />
          ))}
        </div>
        <span className="playhead" style={{ left: `${(position * 100).toFixed(2)}%` }} aria-hidden="true" />
        <input
          type="range"
          min={0}
          max={1000}
          value={Math.round(position * 1000)}
          aria-label={copy.seekLabel}
          onChange={(event) => seek(Number(event.target.value) / 1000)}
        />
      </div>
      <div className="cues">
        {copy.cues.map((cue, index) => (
          <button
            key={cue.time}
            type="button"
            aria-pressed={index === current}
            style={{ left: `${cue.start * 100}%`, width: `${(cue.end - cue.start) * 100}%` }}
            onClick={() => seek(cue.start + 0.02)}
          >
            <small>{cue.time}</small>
            <span>{cue.before}{wordOf(cue)}{cue.after}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
