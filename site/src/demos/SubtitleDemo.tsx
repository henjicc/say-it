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

/** 播放头走到这里时，把第一句里识别错的词改正。 */
const FIX_AT = 0.2;

export function SubtitleDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.subtitleDemo;
  const ref = useRef<HTMLDivElement>(null);
  const inView = useInView(ref, 0.5);
  const [position, setPosition] = useState(0.06);

  useEffect(() => {
    if (!inView || prefersReducedMotion()) return;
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
  }, [inView]);

  const current = copy.cues.findIndex((cue) => position >= cue.start && position <= cue.end);
  const fixed = position >= FIX_AT;
  const wordOf = (cue: SubtitleCue) => (fixed ? cue.fixed : cue.wrong);

  return (
    <div className="sub" ref={ref} aria-hidden="true">
      <div className="sub-screen">
        <span className="sub-file">{copy.fileLabel}</span>
        {current >= 0 && (
          <p>
            {copy.cues[current].before}
            {copy.cues[current].wrong && <span className={fixed ? "word is-fixed" : "word"}>{wordOf(copy.cues[current])}</span>}
          </p>
        )}
      </div>
      <div className="track">
        <div className="track-wave">
          {Array.from({ length: BARS }, (_, index) => (
            <i key={index} className={index / BARS <= position ? "is-past" : ""} style={{ height: `${barHeight(index, copy.cues).toFixed(1)}%` }} />
          ))}
        </div>
        <span className="playhead" style={{ left: `${(position * 100).toFixed(2)}%` }} />
      </div>
      <div className="cues">
        {copy.cues.map((cue, index) => (
          <div key={cue.time} className={index === current ? "is-on" : ""} style={{ left: `${cue.start * 100}%`, width: `${(cue.end - cue.start) * 100}%` }}>
            <small>{cue.time}</small>
            <span>{cue.before}{wordOf(cue)}</span>
          </div>
        ))}
      </div>
    </div>
  );
}
