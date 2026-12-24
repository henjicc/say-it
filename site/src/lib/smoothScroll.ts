import { useCallback, useEffect, useRef } from "react";
import Lenis from "lenis";
import "lenis/dist/lenis.css";

/** lerp 越小滑得越久；太小时页面落后于手，容易滚过头。 */
const LERP = 0.14;

/** 锚点位置由 html 的 scroll-padding-top 让出顶栏。滚轮滚动带惯性；弹窗打开时暂停。触屏沿用系统滚动，开启“减少动态效果”时 Lenis 自动退回原生滚动。返回立即跳到某个位置的函数。 */
export function useSmoothScroll(paused: boolean) {
  const lenisRef = useRef<Lenis | null>(null);

  useEffect(() => {
    const lenis = new Lenis({ autoRaf: true, lerp: LERP, anchors: true });
    lenisRef.current = lenis;
    return () => {
      lenis.destroy();
      lenisRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (paused) lenisRef.current?.stop();
    else lenisRef.current?.start();
  }, [paused]);

  // 惯性还没停时直接 window.scrollTo 会被下一帧覆盖，必须经由 Lenis
  return useCallback((top: number) => lenisRef.current?.scrollTo(top, { immediate: true }), []);
}
