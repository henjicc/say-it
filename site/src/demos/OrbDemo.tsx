import { useCallback, useEffect, useRef, useState, type PointerEvent } from "react";
import { OrbIcon } from "@site/components/Icons";
import type { SiteMessages } from "@site/i18n/messages";
import { prefersReducedMotion, useInView, useTyped } from "@site/lib/motion";

/** 在 SHAKE_WINDOW_MS 内左右折返达到次数才算晃动，普通移动不触发。 */
const SHAKE_TURNS = 3;
const SHAKE_WINDOW_MS = 650;
const SHAKE_MIN_PX = 36;

export function OrbDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.orb;
  const areaRef = useRef<HTMLDivElement>(null);
  const inView = useInView(areaRef, 0.55);
  const shake = useRef({ x: 0, from: 0, dir: 0, turns: [] as number[] });
  const [guide, setGuide] = useState(true);
  const [orb, setOrb] = useState<{ x: number; y: number } | null>(null);
  const [run, setRun] = useState(0);
  const [recording, setRecording] = useState(false);
  const [written, setWritten] = useState("");
  const spoken = copy.spoken[Math.max(0, run - 1) % copy.spoken.length];
  const typed = useTyped(spoken, run, 60);
  const finished = run > 0 && typed === spoken;

  const popAt = useCallback((x: number, y: number) => {
    const { clientWidth, clientHeight } = areaRef.current!;
    setOrb({
      x: Math.min(Math.max(x, 40), clientWidth - 40),
      y: Math.min(Math.max(y, 40), clientHeight - 130),
    });
  }, []);

  const begin = useCallback(() => {
    setWritten("");
    setRun((prev) => prev + 1);
    setRecording(true);
  }, []);

  const finish = useCallback(() => {
    setRecording(false);
    setWritten(spoken);
  }, [spoken]);

  // 访客还没动手时，用一个示意光标演示一遍。
  useEffect(() => {
    if (!guide || !inView || orb || prefersReducedMotion()) return;
    const area = areaRef.current!;
    const timers = [
      window.setTimeout(() => popAt(area.clientWidth / 2 + 34, area.clientHeight * 0.4), 2300),
      window.setTimeout(begin, 3200),
    ];
    return () => timers.forEach((timer) => window.clearTimeout(timer));
  }, [guide, inView, orb, popAt, begin]);

  // 演示时自动结束；访客自己操作时，说完后也自动结束，避免停在录音状态。
  useEffect(() => {
    if (!recording || !finished) return;
    const timer = window.setTimeout(finish, 700);
    return () => window.clearTimeout(timer);
  }, [recording, finished, finish]);

  const takeOver = () => {
    if (!guide) return;
    setGuide(false);
    if (!recording) setOrb(null);
  };

  const onMove = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType !== "mouse") return;
    takeOver();
    const rect = event.currentTarget.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const s = shake.current;
    const dir = Math.sign(x - s.x);
    if (dir !== 0 && dir !== s.dir) {
      if (Math.abs(s.x - s.from) >= SHAKE_MIN_PX) s.turns.push(event.timeStamp);
      s.from = s.x;
      s.dir = dir;
    }
    s.x = x;
    s.turns = s.turns.filter((time) => event.timeStamp - time < SHAKE_WINDOW_MS);
    if (s.turns.length >= SHAKE_TURNS && !recording) {
      s.turns = [];
      setWritten("");
      popAt(x + 34, event.clientY - rect.top - 34);
    }
  };

  const onTap = (event: PointerEvent<HTMLDivElement>) => {
    if (event.pointerType === "mouse" || recording || (event.target as HTMLElement).closest(".orb")) return;
    setGuide(false);
    const rect = event.currentTarget.getBoundingClientRect();
    setWritten("");
    popAt(event.clientX - rect.left, event.clientY - rect.top);
  };

  return (
    <div className="orb-area" ref={areaRef} onPointerMove={onMove} onPointerUp={onTap}>
      <p className={`orb-hint ${orb ? "is-off" : ""}`}>
        <span className="for-mouse">{copy.hint}</span>
        <span className="for-touch">{copy.touchHint}</span>
      </p>
      {guide && inView && (
        <svg className="ghost" viewBox="0 0 18 22" aria-hidden="true">
          <path d="M1 1 L1 17 L5.5 13 L8.5 20 L11 19 L8 12.2 L14 12.2 Z" strokeWidth="1.2" strokeLinejoin="round" />
        </svg>
      )}
      {orb && (
        <button
          type="button"
          className={`orb ${recording ? "is-rec" : ""}`}
          style={{ left: orb.x, top: orb.y }}
          aria-label={copy.title}
          onClick={() => (recording ? finish() : begin())}
        >
          {recording ? <span className="mini-wave"><i /><i /><i /><i /><i /></span> : <OrbIcon />}
        </button>
      )}
      <div className={`field ${written ? "is-on" : ""}`}>
        <span className={written || recording ? "field-text" : "field-text is-empty"}>
          {written || (recording ? typed : copy.placeholder)}
        </span>
        <i className="caret" />
      </div>
    </div>
  );
}
