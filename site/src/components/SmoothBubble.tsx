import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

const useIsomorphicLayoutEffect = typeof window !== "undefined" ? useLayoutEffect : useEffect;

/**
 * 复刻原生听写气泡（overlay-core/src/indicator.rs）的丝滑宽度跟随动效：
 * 通过 ResizeObserver 持续追踪内部文字真实宽度，外层容器以 240ms ease-out 顺滑过渡宽度，
 * 隐藏态下关闭宽度过渡，避免下一轮出场时从上一轮终宽回跳。
 */
export function SmoothBubble({
  visible,
  top,
  children,
}: {
  visible: boolean;
  top?: number;
  children: ReactNode;
}) {
  const innerRef = useRef<HTMLSpanElement>(null);
  const [boxWidth, setBoxWidth] = useState<number | null>(null);

  useIsomorphicLayoutEffect(() => {
    const el = innerRef.current;
    if (!el) return;

    const measure = () => {
      // 必须使用 offsetWidth（未受外层 scale(1.24) 影响的布局像素），避免气泡宽度被二次放大
      const inner = el.offsetWidth;
      // 12px 左右内边距 + 2px 左右边框 = 26px，最小宽度 44px
      const next = inner > 0 ? Math.max(44, Math.ceil(inner + 26)) : null;
      setBoxWidth(next);
    };

    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [children, visible]);

  return (
    <div className="fd-bub" style={top !== undefined ? { top } : undefined}>
      <div
        className="smooth-bub-box"
        style={{
          width: boxWidth !== null ? `${boxWidth}px` : undefined,
          background: "var(--si-overlay)",
          borderColor: "var(--si-line-strong)",
          boxShadow: "var(--si-shadow-pop)",
          opacity: visible ? 1 : 0,
          transform: visible ? "translate3d(0, 0, 0)" : "translate3d(0, 8px, 0)",
          transition: visible
            ? "width 240ms var(--ease-out), opacity 200ms var(--ease-out), transform 240ms var(--ease-out)"
            : "opacity 180ms var(--ease-out), transform 200ms var(--ease-out)",
        }}
      >
        <span ref={innerRef} className="inline-flex items-center whitespace-nowrap">
          {children}
        </span>
      </div>
    </div>
  );
}

/** 逐字 180ms 轻柔淡入（与原生 indicator.rs 的 TEXT_FRESH_FADE_S = 0.18 一致） */
export function StreamingChars({ text }: { text: string }) {
  const chars = Array.from(text);
  return (
    <>
      {chars.map((ch, idx) => (
        <span key={idx} className="bub-ch-in">
          {ch}
        </span>
      ))}
    </>
  );
}
