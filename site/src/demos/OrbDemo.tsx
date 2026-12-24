import { useRef } from "react";
import { CornerDownLeft } from "lucide-react";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useLoop } from "@site/lib/motion";

const STEPS = ["enter", "shake", "armed", "recording", "processing", "success", "submitted"] as const;
const DURATIONS = [900, 1100, 1000, 2600, 800, 1300, 2600];

/** 软件悬浮球的麦克风图形（overlay-core/src/orb.rs）。 */
const MIC_PATH = "M12 15c1.66 0 2.99-1.34 2.99-3L15 6c0-1.66-1.34-3-3-3S9 4.34 9 6v6c0 1.66 1.34 3 3 3m6.08-3c-.42 0-.77.3-.83.71c-.37 2.61-2.72 4.39-5.25 4.39s-4.88-1.77-5.25-4.39a.84.84 0 0 0-.83-.71c-.52 0-.92.46-.85.97c.46 2.97 2.96 5.3 5.93 5.75V21c0 .55.45 1 1 1s1-.45 1-1v-2.28c2.96-.43 5.47-2.78 5.93-5.75a.857.857 0 0 0-.85-.97";

/** 晃动鼠标、点悬浮球说话、再点一下结束、点回车发送的完整过程。 */
export function OrbDemo({ messages }: { messages: SiteMessages }) {
  const { chats, placeholder } = messages.orb;
  const ref = useRef<HTMLDivElement>(null);
  const inView = useInView(ref, 0.5);
  const { step, round } = useLoop(DURATIONS, inView, STEPS.length - 1);
  const phase = STEPS[step];
  const chat = chats[round % chats.length];
  const sent = phase === "submitted";
  const written = phase === "success";

  return (
    <div className={`orb-area is-${phase}`} ref={ref} aria-hidden="true">
      <div className="chat">
        <p>{chat.from}</p>
        <p className={`mine ${sent ? "is-on" : ""}`}>{chat.reply}</p>
      </div>
      <div className={`field ${written ? "is-on" : ""}`}>
        <span className={written ? "field-text" : "field-text is-empty"}>{written ? chat.reply : placeholder}</span>
        <i className="caret" />
      </div>
      <div className="orb-spot">
        {step >= 2 && (
          <span className="orb">
            {phase === "armed" && <svg viewBox="0 0 24 24" fill="currentColor"><path d={MIC_PATH} /></svg>}
            {phase === "recording" && <span className="orb-wave"><i /><i /><i /><i /><i /></span>}
            {phase === "processing" && <span className="orb-spin" />}
            {step >= 5 && <CornerDownLeft strokeWidth={1.8} />}
          </span>
        )}
        <span className="cursor-move">
          <svg className="cursor" viewBox="0 0 18 22"><path d="M1 1 L1 17 L5.5 13 L8.5 20 L11 19 L8 12.2 L14 12.2 Z" strokeWidth="1.2" strokeLinejoin="round" /></svg>
        </span>
      </div>
    </div>
  );
}
