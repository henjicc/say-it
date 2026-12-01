import { useRef, type RefCallback, type RefObject } from "react";
import { useScrollFade } from "@/hooks/useScrollFade";
import { cn } from "@/lib/cn";

/**
 * 纵向滚动羽化容器：
 * 内层负责滚动与内容边缘 mask 羽化，外层在上下边缘叠加不被 mask 裁切的柔和景深阴影，
 * 即使视口边缘落在行间留白处也能清晰提示还有隐藏内容；滚至尽头或未溢出时平滑消隐。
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
  const shellRef = useRef<HTMLDivElement>(null);
  const setViewportRef = useScrollFade(viewportRef, shellRef);
  const Viewport = as;

  return (
    <div ref={shellRef} className={cn("scroll-fade-shell relative flex min-h-0 flex-col", className)}>
      <Viewport
        ref={setViewportRef as RefCallback<HTMLElement>}
        className={cn("scroll-fade-viewport min-h-0 flex-auto overflow-y-auto", viewportClassName)}
      >
        {children}
      </Viewport>
    </div>
  );
}
