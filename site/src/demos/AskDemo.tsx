import { useEffect, useRef, useState } from "react";
import { MicIcon } from "@site/components/Icons";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useTyped } from "@site/lib/motion";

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
  const inView = useInView(ref, 0.6);
  const [picked, setPicked] = useState<number | null>(null);
  const [run, setRun] = useState(0);
  const typed = useTyped(picked === null ? "" : copy.questions[picked].answer, run, 28);

  const pick = (index: number) => {
    setPicked(index);
    setRun((prev) => prev + 1);
  };

  // 比旁边的改写演示晚一步，两边不同时播放。
  useEffect(() => {
    if (!inView || run > 0) return;
    const timer = window.setTimeout(() => pick(0), 2600);
    return () => window.clearTimeout(timer);
  }, [inView, run]);

  return (
    <div className="panel" ref={ref}>
      <div className="code">
        <pre>{CODE.map((line, index) => (
          <span key={line} className={picked === 1 && index === 3 ? "is-hit" : ""}>{line}</span>
        ))}</pre>
        <div className={`answer ${picked === null ? "" : "is-on"}`}>
          <b>{copy.answerLabel}</b>
          <p>{typed}</p>
        </div>
      </div>
      <div className="says">
        {copy.questions.map((question, index) => (
          <button key={question.say} type="button" aria-pressed={picked === index} onClick={() => pick(index)}>
            <MicIcon />{question.say}
          </button>
        ))}
      </div>
    </div>
  );
}
