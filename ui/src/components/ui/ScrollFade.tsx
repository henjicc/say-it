import { useCallback, useRef, type RefCallback, type RefObject } from "react";
import { ChevronDown } from "lucide-react";
import { useScrollFade } from "@/hooks/useScrollFade";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

/**
 * 纵向滚动柔雾羽化容器：
 * 内层边缘通过 mask-image 自然融进底色（无灰带与割裂线），底部中央附带一枚无框呼吸微箭头，
 * 仅在下方仍有隐藏内容时显现，点击可平滑向下滚；滚至尽头或内容未溢出时自动消隐。
 */
export function ScrollFade({
  as = "div",
  className,
  viewportClassName,
  viewportRef,
  children,
}: {
  as?: "div" | "main";
  className?: string;
  viewportClassName?: string;
  viewportRef?: RefObject<HTMLElement | null>;
  children: React.ReactNode;
}) {
  const t = useT();
  const shellRef = useRef<HTMLDivElement>(null);
  const internalViewportRef = useRef<HTMLElement | null>(null);
  const activeViewportRef = viewportRef ?? internalViewportRef;
  const setViewportRef = useScrollFade(activeViewportRef, shellRef);
  const Viewport = as;

  const scrollDown = useCallback(() => {
    const el = activeViewportRef.current;
    if (!el) return;
    const step = Math.max(160, Math.round(el.clientHeight * 0.55));
    el.scrollBy({ top: step, behavior: "smooth" });
  }, [activeViewportRef]);

  return (
    <div ref={shellRef} className={cn("scroll-fade-shell relative flex min-h-0 flex-col", className)}>
      <Viewport
        ref={setViewportRef as RefCallback<HTMLElement>}
        className={cn("scroll-fade-viewport min-h-0 flex-auto overflow-y-auto", viewportClassName)}
      >
        {children}
      </Viewport>
      <button
        type="button"
        tabIndex={-1}
        aria-hidden="true"
        title={t("common.scrollFade.scrollMore")}
        onClick={scrollDown}
        className="scroll-fade-chevron"
      >
        <ChevronDown className="h-[15px] w-[15px]" strokeWidth={2.1} />
      </button>
    </div>
  );
}
