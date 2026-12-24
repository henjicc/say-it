import { useEffect, useRef } from "react";

const MIN_THUMB_PX = 48;
const IDLE_MS = 1100;

/** 自绘滚动条：浮在页面上、不占宽度，滚动或鼠标靠近右侧时出现，可以拖动。触屏使用系统自带的。 */
export function ScrollThumb({ onSeek }: { onSeek: (top: number) => void }) {
  const railRef = useRef<HTMLDivElement>(null);
  const thumbRef = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const rail = railRef.current!;
    const thumb = thumbRef.current!;
    const root = document.documentElement;
    let idle = 0;
    let grab: number | null = null;

    const measure = () => {
      const max = root.scrollHeight - window.innerHeight;
      const size = Math.max(MIN_THUMB_PX, (rail.clientHeight * window.innerHeight) / root.scrollHeight);
      return { max, size, room: rail.clientHeight - size };
    };
    const place = () => {
      const { max, size, room } = measure();
      rail.hidden = max <= 0;
      thumb.style.height = `${size}px`;
      thumb.style.transform = `translateY(${max > 0 ? (window.scrollY / max) * room : 0}px)`;
    };
    const show = () => {
      rail.classList.add("is-on");
      window.clearTimeout(idle);
      idle = window.setTimeout(() => {
        if (grab === null) rail.classList.remove("is-on");
      }, IDLE_MS);
    };
    const onScroll = () => {
      place();
      show();
    };
    const onDown = (event: PointerEvent) => {
      event.preventDefault();
      grab = event.clientY - thumb.getBoundingClientRect().top;
      thumb.setPointerCapture(event.pointerId);
      show();
    };
    const onMove = (event: PointerEvent) => {
      if (grab === null) return;
      const { max, room } = measure();
      onSeek(((event.clientY - grab - rail.getBoundingClientRect().top) / room) * max);
    };
    const onUp = () => {
      grab = null;
      show();
    };

    place();
    const resizeObserver = new ResizeObserver(place);
    resizeObserver.observe(document.body);
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("resize", place);
    thumb.addEventListener("pointerdown", onDown);
    thumb.addEventListener("pointermove", onMove);
    thumb.addEventListener("lostpointercapture", onUp);
    return () => {
      window.clearTimeout(idle);
      resizeObserver.disconnect();
      window.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", place);
      thumb.removeEventListener("pointerdown", onDown);
      thumb.removeEventListener("pointermove", onMove);
      thumb.removeEventListener("lostpointercapture", onUp);
    };
  }, [onSeek]);

  return <div className="scroll-rail" ref={railRef} aria-hidden="true"><span ref={thumbRef} /></div>;
}
