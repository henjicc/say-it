import { CircleAlert } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/cn";

/**
 * 按需权限提示条：用于新手引导与功能页内对应能力缺失系统权限时的就地强提醒。
 * 遵循 DESIGN.md：纯色低饱和语义底 + 1px 描边 + 无渐变发光。
 */
export function PermissionCallout({
  tone = "warn",
  title,
  description,
  error,
  actionLabel,
  actionVariant,
  disabled = false,
  onAction,
  className,
}: {
  tone?: "warn" | "error";
  title: string;
  description: string;
  error?: string;
  actionLabel: string;
  actionVariant?: "primary" | "ghost";
  disabled?: boolean;
  onAction: () => void;
  className?: string;
}) {
  const isError = tone === "error";
  const variant = actionVariant ?? (isError ? "primary" : "ghost");
  return (
    <div
      role={isError ? "alert" : "status"}
      className={cn(
        "flex items-center justify-between gap-3 rounded-[var(--radius-sm)] border px-3 py-2.5",
        isError
          ? "border-[color-mix(in_srgb,var(--color-err)_34%,transparent)] bg-[color-mix(in_srgb,var(--color-err)_8%,transparent)]"
          : "border-[color-mix(in_srgb,var(--color-warn)_34%,transparent)] bg-[color-mix(in_srgb,var(--color-warn)_8%,transparent)]",
        className,
      )}
    >
      <div className="flex min-w-0 items-start gap-2">
        <CircleAlert
          aria-hidden
          className={cn(
            "mt-0.5 h-4 w-4 shrink-0",
            isError ? "text-[var(--color-err)]" : "text-[var(--color-warn)]",
          )}
          strokeWidth={1.8}
        />
        <div className="min-w-0 space-y-0.5">
          <div className="text-xs font-medium text-[var(--color-fg)]">{title}</div>
          <p className="text-[11.5px] leading-relaxed text-[var(--color-fg-muted)]">{description}</p>
          {error && (
            <p className="text-[11px] leading-snug text-[var(--color-err)]">{error}</p>
          )}
        </div>
      </div>
      <Button
        size="sm"
        variant={variant}
        disabled={disabled}
        onClick={onAction}
        className="shrink-0"
      >
        {actionLabel}
      </Button>
    </div>
  );
}
