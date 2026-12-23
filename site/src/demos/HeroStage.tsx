import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SpokenText } from "@site/components/SpokenText";
import { VoiceWave } from "@site/components/VoiceWave";
import { finalText, type SiteMessages } from "@site/i18n/messages";
import { prefersReducedMotion, useInView } from "@site/lib/motion";

type Phase = "idle" | "talk" | "fix" | "done";

const CHAR_MS = 62;
const CUT_MS = 430;
const AUTO_REST_MS = 2600;

/** 首屏听写：访客不动时自动轮播，点按或按住键帽后改由访客控制。 */
export function HeroStage({ messages }: { messages: SiteMessages }) {
  const { samples, keyHint, placeholder } = messages.hero;
  const stageRef = useRef<HTMLDivElement>(null);
  const inView = useInView(stageRef, 0.3);
  const [auto, setAuto] = useState(true);
  const [held, setHeld] = useState(false);
  const [phase, setPhase] = useState<Phase>("idle");
  const [index, setIndex] = useState(0);
  const [count, setCount] = useState(0);
  const [step, setStep] = useState(-1);
  const [written, setWritten] = useState("");

  const parts = samples[index % samples.length];
  const raw = useMemo(() => Array.from(parts.map((p) => (typeof p === "string" ? p : p.from)).join("")), [parts]);
  const cuts = parts.filter((part) => typeof part !== "string").length;

  const start = useCallback((next: number) => {
    setIndex(next);
    setCount(0);
    setStep(-1);
    setWritten("");
    setPhase("talk");
  }, []);

  useEffect(() => {
    setPhase("idle");
    setWritten("");
  }, [samples]);

  // 自动轮播：进入视口后开始，一句写完停一会儿再说下一句。
  useEffect(() => {
    if (!auto || !inView || prefersReducedMotion()) return;
    if (phase !== "idle" && phase !== "done") return;
    const timer = window.setTimeout(
      () => start(phase === "idle" ? 0 : (index + 1) % samples.length),
      phase === "idle" ? 2200 : AUTO_REST_MS,
    );
    return () => window.clearTimeout(timer);
  }, [auto, inView, phase, index, samples.length, start]);

  useEffect(() => {
    if (phase === "talk") {
      if (count < raw.length) {
        const timer = window.setTimeout(() => setCount(count + 1), CHAR_MS);
        return () => window.clearTimeout(timer);
      }
      // 说完后仍按着键，就等松手再整理。
      if (held) return;
      const timer = window.setTimeout(() => setPhase("fix"), 180);
      return () => window.clearTimeout(timer);
    }
    if (phase === "fix") {
      const timer = window.setTimeout(() => {
        if (step < cuts) {
          setStep(step + 1);
          return;
        }
        setWritten(finalText(parts));
        setPhase("done");
      }, CUT_MS);
      return () => window.clearTimeout(timer);
    }
  }, [phase, count, raw.length, held, step, cuts, parts]);

  const press = () => {
    setAuto(false);
    setHeld(true);
    if (phase === "idle" || phase === "done") start(phase === "idle" ? 0 : (index + 1) % samples.length);
  };

  const talking = phase === "talk";
  return (
    <div className="hero-stage" ref={stageRef}>
      <div className={`field ${phase === "done" ? "is-on" : ""}`}>
        <span className={written ? "field-text" : "field-text is-empty"}>{written || (phase === "idle" ? placeholder : "")}</span>
        <i className="caret" />
      </div>
      <div className="bubble-row">
        <div className={`bubble ${talking && count > 0 || phase === "fix" ? "is-on" : ""}`}>
          {phase === "fix" ? <SpokenText parts={parts} step={step} /> : raw.slice(0, count).join("")}
        </div>
      </div>
      <div className="key-row">
        <VoiceWave speaking={talking} />
        <button
          type="button"
          className={`key ${talking || held ? "is-down" : ""}`}
          onPointerDown={press}
          onPointerUp={() => setHeld(false)}
          onPointerLeave={() => setHeld(false)}
          onPointerCancel={() => setHeld(false)}
          onContextMenu={(event) => event.preventDefault()}
          onKeyDown={(event) => {
            if (event.key !== " " && event.key !== "Enter") return;
            event.preventDefault();
            if (!event.repeat) press();
          }}
          onKeyUp={() => setHeld(false)}
          onBlur={() => setHeld(false)}
        >
          <b>CapsLock</b>
          <span>{keyHint}</span>
        </button>
      </div>
    </div>
  );
}
