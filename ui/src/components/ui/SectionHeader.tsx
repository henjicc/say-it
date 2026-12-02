import { cn } from "@/lib/cn";

/** 分组标题：分组面上方的一行小号标题，可选右侧操作区。 */
export function SectionHeader({
  title,
  right,
  className,
}: {
  title: React.ReactNode;
  /** 保留兼容入参，分组标题不再挂悬停气泡遮挡下方内容。 */
  description?: React.ReactNode;
  right?: React.ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("flex min-h-6 items-center gap-3", className)}>
      <h2 className="flex-1 text-xs font-semibold text-[var(--color-fg-subtle)]">{title}</h2>
      {right && <div className="flex flex-none items-center gap-2">{right}</div>}
    </div>
  );
}
