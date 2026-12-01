import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";

export type SlideDirection = -1 | 0 | 1;
export type SlideAxis = "x" | "y";

const PANEL_TRANSITION_MS = 280;

interface ExitingLayer {
  key: string;
  node: React.ReactNode;
  dir: SlideDirection;
  axis: SlideAxis;
  seq: number;
}

function enterClassFor(axis: SlideAxis, dir: SlideDirection): string {
  if (dir === 0) return "cross-slide-in-fade";
  if (axis === "y") return dir > 0 ? "cross-slide-in-down" : "cross-slide-in-up";
  return dir > 0 ? "cross-slide-in-right" : "cross-slide-in-left";
}

function exitClassFor(axis: SlideAxis, dir: SlideDirection): string {
  if (dir === 0) return "cross-slide-out-fade";
  if (axis === "y") return dir > 0 ? "cross-slide-out-up" : "cross-slide-out-down";
  return dir > 0 ? "cross-slide-out-left" : "cross-slide-out-right";
}

/**
 * 统一的无闪烁重叠交叉过渡容器：
 * 切换时保留旧内容实例不卸载并柔和滑出淡退，同时新内容在上层滑入淡入，
 * 避免旧内容先消失、新内容再从 0 透明出现的空白闪烁；动画结束后自动卸载旧层并清理合成层。
 */
export function CrossSlide({
  activeKey,
  direction = 0,
  axis = "x",
  layout = "flow",
  surfaceClassName,
  className,
  panelClassName,
  children,
}: {
  activeKey: string;
  direction?: SlideDirection;
  axis?: SlideAxis;
  layout?: "fill" | "flow";
  surfaceClassName?: string;
  className?: string;
  panelClassName?: string;
  children: React.ReactNode;
}) {
  const [prevKey, setPrevKey] = useState(activeKey);
  const [exiting, setExiting] = useState<ExitingLayer | null>(null);
  const latestRef = useRef<{ key: string; node: React.ReactNode }>({ key: activeKey, node: children });

  if (activeKey !== prevKey) {
    const outgoing = latestRef.current;
    setPrevKey(activeKey);
    if (outgoing.key === prevKey) {
      setExiting({
        key: prevKey,
        node: outgoing.node,
        dir: direction,
        axis,
        seq: (exiting?.seq ?? 0) + 1,
      });
    } else if (exiting !== null) {
      setExiting(null);
    }
  }

  useLayoutEffect(() => {
    latestRef.current = { key: activeKey, node: children };
  });

  useEffect(() => {
    if (!exiting) return;
    const seq = exiting.seq;
    const timer = window.setTimeout(() => {
      setExiting((current) => (current?.seq === seq ? null : current));
    }, PANEL_TRANSITION_MS + 60);
    return () => window.clearTimeout(timer);
  }, [exiting]);

  const transitioning = exiting !== null && exiting.key !== activeKey;
  const transitionSeq = exiting?.seq;

  const layers: Array<{ key: string; node: React.ReactNode; isExiting: boolean }> = transitioning
    ? [
        { key: exiting.key, node: exiting.node, isExiting: true },
        { key: activeKey, node: children, isExiting: false },
      ]
    : [{ key: activeKey, node: children, isExiting: false }];

  return (
    <div
      className={cn(
        "relative",
        layout === "fill" && "flex min-h-0 min-w-0 flex-1 overflow-hidden",
        className,
      )}
    >
      {layers.map((layer) => {
        const isEntering = transitioning && !layer.isExiting;
        const motionClass = isEntering
          ? enterClassFor(exiting.axis, exiting.dir)
          : layer.isExiting
            ? exitClassFor(exiting.axis, exiting.dir)
            : "";

        return (
          <div
            key={layer.key}
            aria-hidden={layer.isExiting ? true : undefined}
            onAnimationEnd={isEntering ? (event) => {
              if (event.target !== event.currentTarget) return;
              setExiting((current) => (current?.seq === transitionSeq ? null : current));
            } : undefined}
            className={cn(
              panelClassName,
              layout === "fill" && (
                isEntering
                  ? cn("absolute inset-0 z-[2] flex min-h-0 min-w-0", surfaceClassName, motionClass)
                  : layer.isExiting
                    ? cn("pointer-events-none absolute inset-0 z-[1] flex min-h-0 min-w-0", surfaceClassName, motionClass)
                    : "flex min-h-0 min-w-0 flex-1"
              ),
              layout === "flow" && (
                isEntering
                  ? cn("relative z-[2]", surfaceClassName, motionClass)
                  : layer.isExiting
                    ? cn("pointer-events-none absolute inset-x-0 top-0 z-[1]", surfaceClassName, motionClass)
                    : undefined
              ),
            )}
          >
            {layer.node}
          </div>
        );
      })}
    </div>
  );
}
