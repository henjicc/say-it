import { useEffect, useState } from "react";
import { finalText, type SpokenPart } from "@site/i18n/messages";
import { prefersReducedMotion } from "@site/lib/motion";
import { SpokenText } from "./SpokenText";

/** 主标题先带着语气词出现，再逐个划掉。预渲染与读屏拿到的始终是整理后的标题。 */
export function Headline({ parts }: { parts: readonly SpokenPart[] }) {
  const text = finalText(parts);
  const [step, setStep] = useState<number | null>(null);

  useEffect(() => {
    if (prefersReducedMotion()) return;
    setStep(-1);
    const cuts = parts.filter((part) => typeof part !== "string").length;
    const timers = Array.from({ length: cuts + 1 }, (_, i) => window.setTimeout(() => setStep(i), 1000 + i * 620));
    return () => timers.forEach((timer) => window.clearTimeout(timer));
  }, [parts]);

  return (
    <h1 aria-label={text}>
      {step === null ? text : <span aria-hidden="true"><SpokenText parts={parts} step={step} /></span>}
    </h1>
  );
}
