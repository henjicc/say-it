import { useEffect, useState, type RefObject } from "react";

export function prefersReducedMotion(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 演示只在自己处于视口中部时播放，避免同一页面多个动画同时运行。 */
export function useInView(ref: RefObject<HTMLElement | null>, threshold = 0.45): boolean {
  const [inView, setInView] = useState(false);
  useEffect(() => {
    if (!ref.current) return;
    const observer = new IntersectionObserver(([entry]) => setInView(entry.isIntersecting), { threshold });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, [ref, threshold]);
  return inView;
}

/** 从 0 逐字数到 text 末尾；text 变化或 run 变化时重新开始。 */
export function useTyped(text: string, run: number, speedMs = 45): string {
  const [count, setCount] = useState(0);
  const chars = Array.from(text);
  useEffect(() => {
    if (run === 0) return;
    if (prefersReducedMotion()) {
      setCount(Infinity);
      return;
    }
    setCount(0);
    const timer = window.setInterval(() => {
      setCount((prev) => {
        if (prev >= chars.length) window.clearInterval(timer);
        return prev + 1;
      });
    }, speedMs);
    return () => window.clearInterval(timer);
  }, [text, run, speedMs]);
  return chars.slice(0, count).join("");
}
