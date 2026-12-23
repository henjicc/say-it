import { useEffect, useRef } from "react";
import { prefersReducedMotion } from "@site/lib/motion";

/**
 * 横贯整屏的声波：从中心向两侧传开。speaking 时升起，平时只对附近的鼠标有反应。
 * 颜色取自元素的 color（平时）与 --wave-on（说话时），--wave-gap 是中间留给键帽的宽度。
 */
export function VoiceWave({ speaking }: { speaking: boolean }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const speakingRef = useRef(speaking);
  speakingRef.current = speaking;

  useEffect(() => {
    const canvas = canvasRef.current!;
    const ctx = canvas.getContext("2d")!;
    const still = prefersReducedMotion();
    let raf = 0;
    let level = 0;
    let width = 0;
    let height = 0;
    let pointer = -9999;
    let pointerLevel = 0;
    let pointerInside = false;

    const resize = () => {
      const ratio = Math.min(window.devicePixelRatio || 1, 2);
      width = canvas.clientWidth;
      height = canvas.clientHeight;
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
      if (still) draw(0);
    };

    const draw = (now: number) => {
      const style = getComputedStyle(canvas);
      const t = now / 1000;
      level += ((speakingRef.current ? 1 : 0) - level) * 0.09;
      pointerLevel += ((pointerInside ? 1 : 0) - pointerLevel) * 0.1;
      ctx.clearRect(0, 0, width, height);
      const gap = width < 700 ? 8 : 11;
      const bar = width < 700 ? 3 : 4;
      const center = width / 2;
      const count = Math.ceil(center / gap);
      const idle = style.color;
      const on = style.getPropertyValue("--wave-on");
      const hollow = parseFloat(style.getPropertyValue("--wave-gap")) / 2;
      for (let i = -count; i <= count; i += 1) {
        const x = center + i * gap;
        const distance = Math.abs(i);
        if (distance * gap < hollow) continue;
        const travel = distance * 0.34 - t * 7;
        const voice = Math.abs(Math.sin(travel) * 0.55 + Math.sin(travel * 0.43 + 1.7) * 0.3 + Math.sin(distance * 1.9) * 0.25);
        const falloff = 1 - (distance / count) * 0.72;
        const near = Math.exp(-(((x - pointer) / 90) ** 2)) * pointerLevel;
        const breathe = 0.02 + 0.025 * (1 + Math.sin(distance * 0.22 - t * 1.3));
        const size = Math.max(bar, height * Math.min(0.96, breathe + voice * falloff * level * 0.95 + near * (0.22 + voice * 0.2)));
        const y = (height - size) / 2;
        ctx.globalAlpha = 1;
        ctx.fillStyle = idle;
        ctx.beginPath();
        ctx.roundRect(x - bar / 2, y, bar, size, bar / 2);
        ctx.fill();
        const tint = Math.max(level, near);
        if (tint > 0.02) {
          ctx.globalAlpha = tint;
          ctx.fillStyle = on;
          ctx.fill();
        }
      }
    };

    const loop = (now: number) => {
      draw(now);
      raf = window.requestAnimationFrame(loop);
    };

    const onPointer = (event: PointerEvent) => {
      if (event.pointerType !== "mouse") return;
      const rect = canvas.getBoundingClientRect();
      pointer = event.clientX - rect.left;
      pointerInside = event.clientY > rect.top - 40 && event.clientY < rect.bottom + 40;
    };

    const resizeObserver = new ResizeObserver(resize);
    resizeObserver.observe(canvas);
    const visibility = new IntersectionObserver(([entry]) => {
      window.cancelAnimationFrame(raf);
      if (entry.isIntersecting && !still) raf = window.requestAnimationFrame(loop);
    });
    visibility.observe(canvas);
    window.addEventListener("pointermove", onPointer, { passive: true });
    return () => {
      window.cancelAnimationFrame(raf);
      resizeObserver.disconnect();
      visibility.disconnect();
      window.removeEventListener("pointermove", onPointer);
    };
  }, []);

  return <canvas ref={canvasRef} className="wave" aria-hidden="true" />;
}
