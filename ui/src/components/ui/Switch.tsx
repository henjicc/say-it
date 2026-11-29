import { cn } from "@/lib/cn";

/** 开关：受控切换控件，选中态填充强调色。 */
export function Switch({
  checked,
  onChange,
  disabled,
  label,
  className,
  id,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: string;
  className?: string;
  id?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      id={id}
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative inline-flex h-[19px] w-[34px] flex-none cursor-pointer items-center rounded-full transition-colors duration-[var(--dur-fast)]",
        "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
        checked ? "bg-[var(--color-accent-control)]" : "bg-[var(--color-switch-off)]",
        disabled && "cursor-not-allowed opacity-50",
        className,
      )}
    >
      <span
        className={cn(
          "inline-block h-[15px] w-[15px] transform rounded-full bg-white shadow-[0_1px_2px_rgba(0,0,0,0.3)] transition-transform duration-[var(--dur-fast)]",
          checked ? "translate-x-[17px]" : "translate-x-[2px]",
        )}
        aria-hidden
      />
    </button>
  );
}
