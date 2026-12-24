import { useRef } from "react";
import { Mic } from "lucide-react";
import { Typed } from "@site/components/Typed";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useLoop } from "@site/lib/motion";

/** 与 AskDemo 周期相同、错开半个周期，左右并排时轮流播放。 */
export const TURN_MS = [700, 1700, 5600] as const;

export function RewriteDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.rewrite;
  const ref = useRef<HTMLDivElement>(null);
  const { step, round } = useLoop(TURN_MS, useInView(ref, 0.6), 2);
  const command = copy.commands[round % copy.commands.length];

  return (
    <div className="panel" ref={ref} aria-hidden="true">
      <div className="doc">
        <i /><i />
        <p><mark>{step === 2 ? <Typed key={round} text={command.result} /> : copy.original}</mark></p>
        <i /><i />
      </div>
      <p className={`said ${step > 0 ? "is-on" : ""}`}><Mic size={17} strokeWidth={1.75} />{command.say}</p>
    </div>
  );
}
