import type { CSSProperties } from "react";
import type { SpokenPart } from "@site/i18n/messages";

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) em += ch === " " ? 0.34 : ch.charCodeAt(0) < 128 ? 0.64 : 1.05;
  return { "--w": `${em.toFixed(2)}em` } as CSSProperties;
}

/**
 * 口述原文与整理过程。step 为已处理的修改处数量：第 step 处正在划线，之前的已收起。
 * step 为 -1 时原样显示。
 */
export function SpokenText({ parts, step }: { parts: readonly SpokenPart[]; step: number }) {
  let slot = -1;
  return parts.map((part, index) => {
    if (typeof part === "string") return <span key={index}>{part}</span>;
    slot += 1;
    const state = slot < step ? "is-gone" : slot === step ? "is-struck" : "";
    return (
      <span key={index}>
        <span className={`cut ${state}`} style={widthEm(part.from)}>{part.from}</span>
        {part.to && <span className={`cut-in ${state}`} style={widthEm(part.to)}>{part.to}</span>}
      </span>
    );
  });
}
