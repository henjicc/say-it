import { useEffect, useState, type RefObject } from "react";

export function prefersReducedMotion(): boolean {
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 默认露出四分之一就算看到：演示要在访客停下之前开始，等到居中才播会像卡住。 */
export function useInView(ref: RefObject<HTMLElement | null>, threshold = 0.25, rootMargin = "0px"): boolean {
  const [inView, setInView] = useState(false);
  useEffect(() => {
    if (!ref.current) return;
    const observer = new IntersectionObserver(([entry]) => setInView(entry.isIntersecting), { threshold, rootMargin });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, [ref, threshold, rootMargin]);
  return inView;
}

/**
 * 按 durations 逐步循环播放，playing 为 false 时停在当前步。
 * delay 只推迟第一步；减少动态效果时直接停在 rest 这一步。
 */
export function useLoop(durations: readonly number[], playing: boolean, rest: number, delay = 0) {
  const [count, setCount] = useState(0);
  const step = count % durations.length;
  const wait = durations[step] + (count === 0 ? delay : 0);
  useEffect(() => {
    if (!playing) return;
    if (prefersReducedMotion()) {
      setCount((prev) => (prev === 0 ? rest : prev));
      return;
    }
    const timer = window.setTimeout(() => setCount(count + 1), wait);
    return () => window.clearTimeout(timer);
  }, [playing, count, wait, rest]);
  return { step, round: Math.floor(count / durations.length), jump: setCount };
}
