import { cn } from "@/lib/cn";

/** 页头：主标题 + 右侧主操作按钮或状态。 */
export function PageHeader({
  title,
  actions,
  className,
}: {
  title: React.ReactNode;
  /** 保留兼容入参，标题本身不再挂悬停气泡遮挡正文。 */
  description?: React.ReactNode;
  actions?: React.ReactNode;
  className?: string;
}) {
  return (
    <header className={cn("flex min-h-8 items-center justify-between gap-6", className)}>
      <div className="min-w-0">
        <h1 className="text-lg font-semibold text-[var(--color-fg)]">{title}</h1>
      </div>
      {actions && <div className="flex flex-none items-center gap-2">{actions}</div>}
    </header>
  );
}
