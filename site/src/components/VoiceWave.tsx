import { useEffect, useRef } from "react";
import { prefersReducedMotion } from "@site/lib/motion";

/**
 * 声波，speaking 时升起。默认从中心向两侧缓慢传开；toward="left" 时从右往左涌向左端，越靠左越高。
 * 鼠标靠近时，附近的声波会被带起来并跟着移动，与说话的起伏叠加。
 * 颜色取自元素的 color（平时）与 --wave-on（说话时）。
 */
export function VoiceWave({ speaking, toward = "sides" }: { speaking: boolean; toward?: "sides" | "left" }) {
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
    let target = 0;
    let pointer = 0;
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
      // 位置略微滞后于鼠标，划过时像水波一样跟上来
      pointer += (target - pointer) * 0.16;
      pointerLevel += ((pointerInside ? 1 : 0) - pointerLevel) * 0.08;
      ctx.clearRect(0, 0, width, height);
      const gap = width < 700 ? 8 : 11;
      const bar = width < 700 ? 3 : 4;
      const left = toward === "left";
      const center = left ? bar / 2 : width / 2;
      const count = Math.ceil((width - center) / gap);
      const idle = style.color;
      const on = style.getPropertyValue("--wave-on");
      for (let i = left ? 0 : -count; i <= count; i += 1) {
        const x = center + i * gap;
        const distance = Math.abs(i);
        const travel = distance * 0.34 + t * (left ? 7 : -2.4);
        const voice = Math.abs(Math.sin(travel) * 0.55 + Math.sin(travel * 0.43 + 1.7) * 0.3 + Math.sin(distance * 1.9) * 0.25);
        const falloff = 1 - (distance / count) * 0.72;
        const near = Math.exp(-(((x - pointer) / 110) ** 2)) * pointerLevel;
        const breathe = 0.02 + 0.025 * (1 + Math.sin(distance * 0.22 + t * (left ? 1.3 : -1.3)));
        const size = Math.max(bar, height * Math.min(0.96, breathe + voice * falloff * level * 0.95 + near * (0.3 + voice * 0.4)));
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
      const inside = event.clientY > rect.top - 30 && event.clientY < rect.bottom + 30;
      target = event.clientX - rect.left;
      // 刚进入时直接落在鼠标处，不从上次离开的位置横扫过来
      if (inside && !pointerInside && pointerLevel < 0.05) pointer = target;
      pointerInside = inside;
    };
    const onLeave = () => {
      pointerInside = false;
    };

    const resizeObserver = new ResizeObserver(resize);
    resizeObserver.observe(canvas);
    const visibility = new IntersectionObserver(([entry]) => {
      window.cancelAnimationFrame(raf);
      if (entry.isIntersecting && !still) raf = window.requestAnimationFrame(loop);
    });
    visibility.observe(canvas);
    window.addEventListener("pointermove", onPointer, { passive: true });
    document.documentElement.addEventListener("pointerleave", onLeave);
    return () => {
      window.cancelAnimationFrame(raf);
      resizeObserver.disconnect();
      visibility.disconnect();
      window.removeEventListener("pointermove", onPointer);
      document.documentElement.removeEventListener("pointerleave", onLeave);
    };
  }, [toward]);

  return <canvas ref={canvasRef} className="wave" aria-hidden="true" />;
}
