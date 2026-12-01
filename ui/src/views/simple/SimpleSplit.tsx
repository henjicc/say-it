import type { CSSProperties } from "react";
import { useScrollFade } from "@/hooks/useScrollFade";
import { cn } from "@/lib/cn";

const SIMPLE_LEFT_PANE_STYLE = { "--row-control-w": "14.5rem" } as CSSProperties;

/**
 * 简单模式统一双栏容器：
 * 左栏固定 368px「顶部对齐配置 + 底部固定主操作锚点」，右栏为纯净无废话舞台/工作台。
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
  const controlsScrollRef = useScrollFade<HTMLDivElement>();
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto md:flex-row md:overflow-hidden">
      <div
        style={SIMPLE_LEFT_PANE_STYLE}
        className="flex w-full flex-none flex-col border-b border-[var(--color-line)] bg-[var(--color-bg)] md:w-[368px] md:border-r md:border-b-0"
      >
        <div
          ref={controlsScrollRef}
          className="scroll-fade flex min-h-0 flex-1 flex-col justify-start gap-[22px] overflow-x-hidden px-[22px] pt-5 pb-6 md:overflow-y-auto"
        >
          {controls}
        </div>
        {footer && (
          <div className="flex flex-none flex-col gap-2 px-[22px] pt-3.5 pb-[18px]">
            {footer}
          </div>
        )}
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
