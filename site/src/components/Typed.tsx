import { useEffect, useState } from "react";
import { prefersReducedMotion } from "@site/lib/motion";

/** 挂载后逐字显示 text；换一句时用 key 重新挂载。 */
export function Typed({ text, ms = 36 }: { text: string; ms?: number }) {
  const [count, setCount] = useState(0);
  const chars = Array.from(text);
  const total = chars.length;
  useEffect(() => {
    if (prefersReducedMotion()) {
      setCount(total);
      return;
    }
    const timer = window.setInterval(() => setCount((prev) => Math.min(prev + 1, total)), ms);
    return () => window.clearInterval(timer);
  }, [total, ms]);
  return <>{chars.slice(0, count).join("")}</>;
}
