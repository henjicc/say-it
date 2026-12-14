import { type ReactNode, useId, useRef } from "react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

export interface TabItem<K extends string = string> {
  key: K;
  label: ReactNode;
  disabled?: boolean;
  title?: string;
}

/**
 * Tabs 的层级变体。默认使用 page，保证现有调用方的视觉与行为不变；
 * 新页面应根据导航层级显式选择 subpage 或 view。
 */
export type TabsVariant = "page" | "subpage" | "view";

interface TabsProps<K extends string> {
  id?: string;
  ariaLabel?: string;
  tabs: TabItem<K>[];
  active: K;
  onChange: (key: K) => void;
  variant?: TabsVariant;
  className?: string;
}

const VARIANT_STYLES: Record<TabsVariant, {
  list: string;
  button: string;
  active: string;
  inactive: string;
}> = {
  page: {
    list: "inline-flex h-[var(--control-h)] w-fit items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]",
    button: "h-full min-w-[var(--segment-min-w)] cursor-pointer rounded-[5px] border px-3 text-[12.5px]",
    active: "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]",
    inactive: "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
  },
  subpage: {
    list: "flex h-[var(--control-h)] w-full items-end gap-5 border-b border-[var(--color-line)]",
    button: "-mb-px h-[var(--control-h-sm)] cursor-pointer border-b-2 border-transparent px-1 text-[13px]",
    active: "border-[var(--color-accent)] font-medium text-[var(--color-fg)]",
    inactive: "text-[var(--color-fg-subtle)] hover:text-[var(--color-fg-muted)]",
  },
  view: {
    list: "inline-flex h-[var(--control-h)] w-fit items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]",
    button: "h-full min-w-[var(--segment-min-w)] cursor-pointer rounded-[5px] border px-3 text-[12.5px]",
    active: "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]",
    inactive: "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
  },
};

export function Tabs<K extends string>({
  id,
  ariaLabel,
  tabs,
  active,
  onChange,
  variant = "page",
  className,
}: TabsProps<K>) {
  const t = useT();
  const resolvedAriaLabel = ariaLabel ?? t("common.tabs.defaultAria");
  const generatedId = useId().replace(/:/g, "");
  const tabsId = id ?? `tabs-${generatedId}`;
  const buttonRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const styles = VARIANT_STYLES[variant];
  // view 变体是表单里的分段选择，没有对应的面板，读屏按单选组播报。
  const choice = variant === "view";

  if (tabs.length <= 1) return null;

  const moveFocus = (nextIndex: number) => {
    const target = tabs[nextIndex];
    if (!target || target.disabled) return;
    onChange(target.key);
    window.requestAnimationFrame(() => buttonRefs.current[nextIndex]?.focus());
  };

  const findEnabled = (start: number, step: 1 | -1) => {
    for (let offset = 0; offset < tabs.length; offset += 1) {
      const idx = (start + offset * step + tabs.length) % tabs.length;
      if (!tabs[idx]?.disabled) return idx;
    }
    return undefined;
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>, index: number) => {
    let nextIndex: number | undefined;
    if (event.key === "ArrowRight") nextIndex = findEnabled((index + 1) % tabs.length, 1);
    if (event.key === "ArrowLeft") nextIndex = findEnabled((index - 1 + tabs.length) % tabs.length, -1);
    if (event.key === "Home") nextIndex = findEnabled(0, 1);
    if (event.key === "End") nextIndex = findEnabled(tabs.length - 1, -1);
    if (nextIndex === undefined) return;
    event.preventDefault();
    moveFocus(nextIndex);
  };

  return (
    <div
      id={tabsId}
      role={choice ? "radiogroup" : "tablist"}
      aria-label={resolvedAriaLabel}
      className={cn(styles.list, className)}
    >
      {tabs.map((tab, index) => {
        const isActive = tab.key === active;
        return (
          <button
            ref={(node) => { buttonRefs.current[index] = node; }}
            key={tab.key}
            id={`${tabsId}-${tab.key}-tab`}
            type="button"
            role={choice ? "radio" : "tab"}
            aria-selected={choice ? undefined : isActive}
            aria-checked={choice ? isActive : undefined}
            aria-controls={!choice && id ? `${tabsId}-${tab.key}-panel` : undefined}
            tabIndex={isActive ? 0 : -1}
            disabled={tab.disabled}
            title={tab.title}
            onClick={() => { if (!tab.disabled) onChange(tab.key); }}
            onKeyDown={(event) => handleKeyDown(event, index)}
            className={cn(
              styles.button,
              "transition-colors duration-[var(--dur-fast)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
              tab.disabled
                ? "cursor-not-allowed border-transparent text-[var(--color-fg-faint)] opacity-55"
                : isActive
                  ? styles.active
                  : styles.inactive,
            )}
          >
            {tab.label}
          </button>
        );
      })}
    </div>
  );
}
