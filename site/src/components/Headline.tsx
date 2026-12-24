import { useEffect, useState } from "react";
import { finalText, type SpokenPart } from "@site/i18n/messages";
import { prefersReducedMotion } from "@site/lib/motion";
import { SpokenText } from "./SpokenText";

/** 主标题先带着语气词出现，再逐个划掉；末尾的词随下方演示切换。预渲染与读屏拿到的始终是整理后的标题。 */
export function Headline({ parts, word, label }: { parts: readonly SpokenPart[]; word: string; label: string }) {
  const [step, setStep] = useState<number | null>(null);

  useEffect(() => {
    if (prefersReducedMotion()) return;
    setStep(-1);
    const cuts = parts.filter((part) => typeof part !== "string").length;
    const timers = Array.from({ length: cuts + 1 }, (_, i) => window.setTimeout(() => setStep(i), 450 + i * 430));
    return () => timers.forEach((timer) => window.clearTimeout(timer));
  }, [parts]);

  return (
    <h1 aria-label={label}>
      <span aria-hidden="true">
        {step === null ? finalText(parts) : <SpokenText parts={parts} step={step} />}
        <em key={word}>{word}</em>
      </span>
    </h1>
  );
}
