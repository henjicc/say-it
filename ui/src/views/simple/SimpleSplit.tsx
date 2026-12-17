import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { ScrollFade } from "@/components/ui/ScrollFade";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import {
  SIMPLE_SPLIT_DEFAULT_WIDTH,
  SIMPLE_SPLIT_DIVIDER_WIDTH,
  SIMPLE_SPLIT_MIN_LEFT,
  SIMPLE_SPLIT_MIN_RIGHT,
  clampSimpleSplitWidth,
  useUiStore,
} from "@/store/useUiStore";

const KEYBOARD_STEP = 16;
const KEYBOARD_STEP_LARGE = 48;

/**
 * 简单模式统一双栏容器：
 * 左栏默认 420px「顶部对齐配置 + 底部固定主操作锚点」，右栏为纯净无废话舞台/工作台；
 * 中间分隔线支持拖拽调宽与双击重置，左右两栏均保留最小宽度防止挤压。
 */
export function SimpleSplit({
  controls,
  footer,
  stage,
  stageClassName,
}: {
  controls: React.ReactNode;
  footer?: React.ReactNode;
  stage: React.ReactNode;
  stageClassName?: string;
}) {
  const t = useT();
  const storedWidth = useUiStore((s) => s.simpleSplitWidth);
  const setStoredWidth = useUiStore((s) => s.setSimpleSplitWidth);
  const containerRef = useRef<HTMLDivElement>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [containerWidth, setContainerWidth] = useState(0);
  const [dragWidth, setDragWidth] = useState<number | null>(null);

  useLayoutEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const syncWidth = () => {
      const next = el.getBoundingClientRect().width;
      if (next > 0) setContainerWidth((prev) => (prev === next ? prev : next));
    };
    syncWidth();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(syncWidth);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => () => {
    dragCleanupRef.current?.();
  }, []);

  const effectiveWidth = clampSimpleSplitWidth(dragWidth ?? storedWidth, containerWidth);
  const maxLeftWidth = containerWidth > 0
    ? Math.max(SIMPLE_SPLIT_MIN_LEFT, Math.floor(containerWidth - SIMPLE_SPLIT_MIN_RIGHT - SIMPLE_SPLIT_DIVIDER_WIDTH))
    : Math.max(SIMPLE_SPLIT_MIN_LEFT, effectiveWidth);
  const dragging = dragWidth !== null;

  const leftPaneStyle = {
    "--simple-left-w": `${effectiveWidth}px`,
    "--row-control-w": "clamp(11.5rem, calc(min(var(--simple-left-w), 100vw) - 10.5rem), 22rem)",
  } as CSSProperties;

  const handlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    dragCleanupRef.current?.();

    const handleEl = event.currentTarget;
    const pointerId = event.pointerId;
    const measureContainer = () => containerRef.current?.getBoundingClientRect().width || containerWidth;
    const initialContainerWidth = measureContainer();
    const startX = event.clientX;
    const startWidth = clampSimpleSplitWidth(storedWidth, initialContainerWidth);
    let latestWidth = startWidth;

    setDragWidth(startWidth);
    try {
      handleEl.setPointerCapture?.(pointerId);
    } catch {
      /* noop */
    }

    const prevCursor = document.body.style.cursor;
    const prevUserSelect = document.body.style.userSelect;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";

    const cleanup = (commit: boolean) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
      window.removeEventListener("blur", onEnd);
      document.body.style.cursor = prevCursor;
      document.body.style.userSelect = prevUserSelect;
      try {
        if (handleEl.hasPointerCapture?.(pointerId)) {
          handleEl.releasePointerCapture?.(pointerId);
        }
      } catch {
        /* noop */
      }
      dragCleanupRef.current = null;
      setDragWidth(null);
      if (commit && latestWidth !== startWidth) {
        setStoredWidth(latestWidth);
      }
    };

    const onMove = (moveEvent: globalThis.PointerEvent) => {
      const next = clampSimpleSplitWidth(
        startWidth + (moveEvent.clientX - startX),
        measureContainer(),
      );
      latestWidth = next;
      setDragWidth(next);
    };

    const onEnd = () => cleanup(true);

    dragCleanupRef.current = () => cleanup(false);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
    window.addEventListener("blur", onEnd);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? KEYBOARD_STEP_LARGE : KEYBOARD_STEP;
    let next: number | null = null;
    if (event.key === "ArrowLeft") {
      next = clampSimpleSplitWidth(effectiveWidth - step, containerWidth);
    } else if (event.key === "ArrowRight") {
      next = clampSimpleSplitWidth(effectiveWidth + step, containerWidth);
    } else if (event.key === "Home") {
      next = SIMPLE_SPLIT_MIN_LEFT;
    } else if (event.key === "End") {
      next = maxLeftWidth;
    }
    if (next === null) return;
    event.preventDefault();
    setStoredWidth(next);
  };

  const handleDoubleClick = () => {
    setStoredWidth(SIMPLE_SPLIT_DEFAULT_WIDTH);
  };

  return (
    <div
      ref={containerRef}
      className="flex min-h-0 flex-1 flex-col overflow-y-auto md:flex-row md:overflow-hidden"
    >
      <div
        style={leftPaneStyle}
        data-simple-split-left=""
        className="flex w-full flex-none flex-col border-b border-[var(--color-line)] bg-[var(--color-bg)] md:w-[var(--simple-left-w)] md:border-b-0"
      >
        <ScrollFade
          className="flex-1"
          viewportClassName="flex flex-col justify-start gap-[22px] overflow-x-hidden overflow-y-visible px-[22px] pt-5 pb-6 md:overflow-y-auto"
        >
          {controls}
        </ScrollFade>
        {footer && (
          <div className="flex flex-none flex-col gap-2 px-[22px] pt-3.5 pb-[18px]">
            {footer}
          </div>
        )}
      </div>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={t("common.split.resizeAria")}
        aria-valuemin={SIMPLE_SPLIT_MIN_LEFT}
        aria-valuemax={maxLeftWidth}
        aria-valuenow={effectiveWidth}
        title={t("common.split.resizeTitle")}
        tabIndex={0}
        onPointerDown={handlePointerDown}
        onDoubleClick={handleDoubleClick}
        onKeyDown={handleKeyDown}
        className={cn(
          "group relative z-10 hidden w-px flex-none cursor-col-resize select-none touch-none bg-[var(--color-line)] outline-none md:block",
          "before:absolute before:inset-y-0 before:-inset-x-[4px] before:content-['']",
        )}
      >
        <span
          aria-hidden
          className={cn(
            "pointer-events-none absolute inset-y-0 left-1/2 w-[3px] -translate-x-1/2 transition-colors duration-[var(--dur-fast)]",
            dragging
              ? "bg-[var(--color-accent)]"
              : "bg-transparent group-hover:bg-[color-mix(in_srgb,var(--color-accent)_48%,transparent)] group-focus-visible:bg-[var(--color-accent)]",
          )}
        />
      </div>
      <div
        className={cn(
          "relative flex min-w-0 flex-1 flex-col items-center justify-center overflow-hidden bg-[var(--color-bg-stage)] px-8 py-7",
          stageClassName,
        )}
      >
        {stage}
      </div>
    </div>
  );
}
