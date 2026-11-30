import { forwardRef } from "react";
import { cn } from "@/lib/cn";

type Variant = "primary" | "ghost" | "text" | "link" | "danger" | "dangerHover" | "dangerText";
type Size = "sm" | "md";

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
}

const variants: Record<Variant, string> = {
  primary:
    "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)] font-medium border border-[color-mix(in_srgb,var(--color-accent-control)_82%,black)] shadow-[inset_0_1px_0_rgba(255,255,255,0.2),0_1px_2px_color-mix(in_srgb,var(--color-accent-control)_24%,transparent)] hover:bg-[var(--color-accent-control-hover)] active:bg-[var(--color-accent-control-active)] disabled:border-transparent disabled:bg-[var(--color-surface-strong)] disabled:text-[var(--color-fg-faint)] disabled:shadow-none",
  /** 独立描边次要按钮（如弹窗「取消」、文件卡「更换」）；工具栏轻操作请用 `text`，不要套白底边框。 */
  ghost:
    "bg-[var(--color-surface)] text-[var(--color-fg)] border border-[var(--color-line-strong)] shadow-[var(--shadow-sm)] hover:border-[var(--color-line-hover)] hover:bg-[var(--color-surface-hover)] active:bg-[var(--color-surface-strong)] disabled:opacity-40",
  /** 无底无框的轻操作：工具栏按钮（播放、倍速、拆分等）、行内操作与次要动作，悬停时浮现柔和底色。 */
  text:
    "bg-transparent text-[var(--color-fg-muted)] border border-transparent hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] active:bg-[var(--color-surface-strong)] disabled:opacity-40",
  /** 列表行里的正向操作（下载、获取）：强调色文字，不画框。 */
  link:
    "bg-transparent text-[var(--color-accent-text)] border border-transparent hover:bg-[var(--accent-soft)] active:bg-[var(--accent-soft-strong)] disabled:text-[var(--color-fg-faint)]",
  danger:
    "bg-[color-mix(in_srgb,var(--color-rec)_14%,transparent)] text-[var(--color-err)] border border-[color-mix(in_srgb,var(--color-rec)_32%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-rec)_22%,transparent)] disabled:opacity-40",
  dangerHover:
    "bg-[var(--color-surface)] text-[var(--color-fg)] border border-[var(--color-line-strong)] hover:border-[color-mix(in_srgb,var(--color-rec)_32%,transparent)] hover:bg-[color-mix(in_srgb,var(--color-rec)_14%,transparent)] hover:text-[var(--color-err)] active:bg-[color-mix(in_srgb,var(--color-rec)_22%,transparent)] disabled:opacity-40",
  /** 列表行里的删除、清除：平时灰色，悬停才变红，不画框。 */
  dangerText:
    "bg-transparent text-[var(--color-fg-subtle)] border border-transparent hover:bg-[color-mix(in_srgb,var(--color-rec)_14%,transparent)] hover:text-[var(--color-err)] active:bg-[color-mix(in_srgb,var(--color-rec)_22%,transparent)] disabled:opacity-40",
};

const sizes: Record<Size, string> = {
  sm: "h-[var(--control-h-sm)] px-2.5 text-xs",
  md: "h-[var(--control-h)] px-3 text-[13px]",
};

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant = "ghost", size = "md", type = "button", ...props }, ref) => {
    return (
      <button
        ref={ref}
        type={type}
        className={cn(
          "inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-[var(--radius-sm)] transition-colors duration-[var(--dur-fast)] active:not-disabled:translate-y-[0.5px]",
          "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
          "disabled:cursor-not-allowed",
          variants[variant],
          sizes[size],
          className,
        )}
        {...props}
      />
    );
  },
);
Button.displayName = "Button";
