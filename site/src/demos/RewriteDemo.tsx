import { useEffect, useRef, useState } from "react";
import { MicIcon } from "@site/components/Icons";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useTyped } from "@site/lib/motion";

export function RewriteDemo({ messages }: { messages: SiteMessages }) {
  const copy = messages.rewrite;
  const ref = useRef<HTMLDivElement>(null);
  const inView = useInView(ref, 0.6);
  const [picked, setPicked] = useState<number | null>(null);
  const [run, setRun] = useState(0);
  const result = picked === null ? "" : copy.commands[picked].result;
  const typed = useTyped(result, run, 32);

  const pick = (index: number) => {
    setPicked(index);
    setRun((prev) => prev + 1);
  };

  // 首次看到时演示第一条指令，之后由访客选择。
  useEffect(() => {
    if (!inView || run > 0) return;
    const timer = window.setTimeout(() => pick(0), 1100);
    return () => window.clearTimeout(timer);
  }, [inView, run]);

  return (
    <div className="panel" ref={ref}>
      <div className="doc">
        <i /><i />
        <p className={picked === null ? "" : "is-done"}><mark>{picked === null ? copy.original : typed || "\u200b"}</mark></p>
        <i /><i />
      </div>
      <div className="says">
        {copy.commands.map((command, index) => (
          <button key={command.say} type="button" aria-pressed={picked === index} onClick={() => pick(index)}>
            <MicIcon />{command.say}
          </button>
        ))}
      </div>
    </div>
  );
}
