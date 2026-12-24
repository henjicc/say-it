import { useEffect, useRef, useState } from "react";
import { Mic } from "lucide-react";
import { Typed } from "@site/components/Typed";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useLoop } from "@site/lib/motion";
import { TURN_MS } from "./RewriteDemo";

const CODE = [
  'for line in open("app.conf"):',
  "    line = line.strip()",
  "    if not line: continue",
  '    name, value = line.split("=")',
  "    settings[name] = value",
];

export function AskDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.ask;
  const ref = useRef<HTMLDivElement>(null);
  const [delay, setDelay] = useState(0);
  const { step, round } = useLoop(TURN_MS, useInView(ref, 0.6), 2, delay);
  const index = round % copy.questions.length;

  useEffect(() => {
    if (window.matchMedia("(min-width: 821px)").matches) setDelay(4000);
  }, []);

  return (
    <div className="panel" ref={ref} aria-hidden="true">
      <div className="code">
        <pre>{CODE.map((line, i) => (
          <span key={line} className={step === 2 && index === 1 && i === 3 ? "is-hit" : ""}>{line}</span>
        ))}</pre>
        <div className={`answer ${step === 2 ? "is-on" : ""}`}>
          <b>{copy.answerLabel}</b>
          <p>{step === 2 && <Typed key={round} text={copy.questions[index].answer} ms={28} />}</p>
        </div>
      </div>
      <p className={`said ${step > 0 ? "is-on" : ""}`}><Mic size={17} strokeWidth={1.75} />{copy.questions[index].say}</p>
    </div>
  );
}
