import { useEffect, useRef, useState } from "react";
import type { SiteMessages, SubtitleCue } from "@site/i18n/messages";

const BARS = 120;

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
/** 固定在屏幕上的这段滚动里，播放头从 START 走到 END。 */
const START = 0.05;
const END = 0.95;

export function SubtitleDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.subtitleDemo;
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState(START);

  useEffect(() => {
    const update = () => {
      const rect = ref.current!.getBoundingClientRect();
      const progress = -rect.top / (rect.height - window.innerHeight);
      setPosition(START + Math.min(1, Math.max(0, progress)) * (END - START));
    };
    update();
    window.addEventListener("scroll", update, { passive: true });
    window.addEventListener("resize", update);
    return () => {
      window.removeEventListener("scroll", update);
      window.removeEventListener("resize", update);
    };
  }, []);

  const current = copy.cues.findIndex((cue) => position >= cue.start && position <= cue.end);
  const fixed = position >= FIX_AT;
  const wordOf = (cue: SubtitleCue) => (fixed ? cue.fixed : cue.wrong);

  return (
    <div className="sub-track" ref={ref}>
      <div className="sub-pin">
        <h2>{copy.title}</h2>
        <p className="say">{copy.say}</p>
        <div className="sub" aria-hidden="true">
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
      </div>
    </div>
  );
}
