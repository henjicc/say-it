import { useEffect, useRef, useState } from "react";
import { Blend, Check, Cloud, ShieldCheck } from "lucide-react";
import { IconButton } from "@/components/ui/IconButton";
import { Tooltip } from "@/components/ui/Tooltip";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import type { ExecutionMode } from "@/lib/tauri";
import {
  EXECUTION_MODE_DESCRIPTIONS,
  EXECUTION_MODE_LABELS,
  useExecutionModeStore,
} from "@/store/useExecutionModeStore";

const MODE_KEYS: readonly ExecutionMode[] = ["custom", "local", "cloud"];

function ModeIcon({ mode, className }: { mode: ExecutionMode; className?: string }) {
  if (mode === "local") return <ShieldCheck className={className} strokeWidth={1.7} aria-hidden />;
  if (mode === "cloud") return <Cloud className={className} strokeWidth={1.7} aria-hidden />;
  return <Blend className={className} strokeWidth={1.7} aria-hidden />;
}

/**
 * 全局运行模式轻量快捷切换器：
 * - `rail`：专业模式左侧导航底部（「设置」上方），与 RailButton 保持一致尺寸；
 * - `titlebar`：简易模式标题栏右侧（「听写历史」旁），纯线性图标按钮 + 悬停提示。
 */
export function ExecutionModeQuickSwitch({ variant }: { variant: "rail" | "titlebar" }) {
  const t = useT();
  const mode = useExecutionModeStore((s) => s.mode);
  const switching = useExecutionModeStore((s) => s.switching);
  const switchMode = useExecutionModeStore((s) => s.switchMode);
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const modeOptions = MODE_KEYS.map((key) => ({
    key,
    label: EXECUTION_MODE_LABELS[key],
    description: EXECUTION_MODE_DESCRIPTIONS[key],
  }));
  const railLabel =
    mode === "local"
      ? t("common.executionMode.localShort")
      : mode === "cloud"
        ? t("common.executionMode.cloudShort")
        : t("common.executionMode.customShort");

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const handleSelect = (target: ExecutionMode) => {
    setOpen(false);
    void switchMode(target);
  };

  const handleMenuKeyDown = (event: React.KeyboardEvent, index: number) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      itemRefs.current[(index + 1) % modeOptions.length]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      itemRefs.current[(index - 1 + modeOptions.length) % modeOptions.length]?.focus();
    }
  };

  const tooltipText = t("common.executionMode.quickSwitchTooltip", { mode: EXECUTION_MODE_LABELS[mode] });

  return (
    <div ref={rootRef} className="no-drag relative">
      {variant === "rail" ? (
        <Tooltip content={tooltipText}>
          <button
            type="button"
            aria-haspopup="menu"
            aria-expanded={open}
            aria-label={tooltipText}
            disabled={switching}
            onClick={() => setOpen((prev) => !prev)}
            className={cn(
              "relative flex h-[46px] w-[48px] cursor-pointer flex-col items-center justify-center gap-0.5 rounded-[var(--radius-sm)] border text-[11px] transition-colors duration-[var(--dur-fast)]",
              "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] disabled:opacity-50",
              open
                ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-semibold text-[var(--color-accent-text)]"
                : "border-transparent text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
            )}
          >
            <span className="h-[17px] w-[17px]">
              <ModeIcon mode={mode} className="h-full w-full" />
            </span>
            {railLabel}
            {mode !== "custom" && (
              <span
                aria-hidden
                className={cn(
                  "absolute top-1.5 right-2 h-1.5 w-1.5 rounded-full ring-2 ring-[var(--color-bg-sidebar)]",
                  mode === "local" ? "bg-[var(--color-ok)]" : "bg-[var(--color-accent)]",
                )}
              />
            )}
          </button>
        </Tooltip>
      ) : (
        <Tooltip content={tooltipText}>
          <span className="relative inline-flex">
            <IconButton
              label={tooltipText}
              size="sm"
              disabled={switching}
              aria-haspopup="menu"
              aria-expanded={open}
              onClick={() => setOpen((prev) => !prev)}
            >
              <ModeIcon mode={mode} className="h-[15px] w-[15px]" />
            </IconButton>
            {mode !== "custom" && (
              <span
                aria-hidden
                className={cn(
                  "pointer-events-none absolute top-1 right-1 h-1.5 w-1.5 rounded-full",
                  mode === "local" ? "bg-[var(--color-ok)]" : "bg-[var(--color-accent)]",
                )}
              />
            )}
          </span>
        </Tooltip>
      )}

      {open && (
        <div
          role="menu"
          data-state="open"
          aria-label={t("common.executionMode.switchAria")}
          className={cn(
            "dropdown-menu-panel absolute z-[var(--z-popover)] w-[228px] rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1 shadow-[var(--shadow-popover)]",
            variant === "rail"
              ? "[--dropdown-origin:bottom_left] bottom-0 left-[calc(100%+8px)]"
              : "[--dropdown-origin:top_right] top-[calc(100%+6px)] right-0",
          )}
        >
          {modeOptions.map((option, index) => {
            const active = mode === option.key;
            return (
              <button
                key={option.key}
                ref={(el) => {
                  itemRefs.current[index] = el;
                }}
                type="button"
                role="menuitemradio"
                aria-checked={active}
                onKeyDown={(event) => handleMenuKeyDown(event, index)}
                onClick={() => handleSelect(option.key)}
                className={cn(
                  "flex w-full cursor-pointer items-start gap-2.5 rounded-[var(--radius-xs)] px-2.5 py-2 text-left transition-colors duration-[var(--dur-fast)]",
                  "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                  active
                    ? "bg-[var(--accent-soft)] text-[var(--color-fg)]"
                    : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
                )}
              >
                <span
                  className={cn(
                    "mt-0.5 flex-none",
                    active ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-subtle)]",
                  )}
                >
                  <ModeIcon mode={option.key} className="h-4 w-4" />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="flex items-center justify-between gap-2 text-[12.5px] font-medium">
                    <span>{option.label}</span>
                    {active && <Check className="h-3.5 w-3.5 text-[var(--color-accent-text)]" aria-hidden />}
                  </span>
                  <span className="mt-0.5 block text-[11.5px] leading-snug text-[var(--color-fg-subtle)]">
                    {option.description}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
