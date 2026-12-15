import { Children, forwardRef, isValidElement, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, ChevronUp } from "lucide-react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";

/**
 * 输入框尺寸。sm 供高密列表使用——必须走这里，不要在页面里用 `h-8`/`h-9` 之类自造高度：
 * 那样既绕开令牌，也会在几个列表之间慢慢漂移出好几种"差不多"的尺寸。
 */
export type ControlSize = "sm" | "md";

/** auto 仅供 textarea：高度随内容增长，只保底不封顶。 */
type FieldSize = ControlSize | "auto";

// 只有 fieldClass 能碰这两个常量。高度和内边距都在 fieldSizes 里，
// 谁要是拿得到不带尺寸的 base，就能拼出一个没有高度的控件——
// 这种错误不报错、不失败，只有截图能发现，所以干脆不给这个入口。
const fieldBase =
  "w-full rounded-[var(--radius-sm)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] text-[var(--color-fg)] shadow-[var(--shadow-sm)] " +
  "placeholder:text-[var(--color-fg-faint)] transition-colors duration-[var(--dur-fast)] " +
  "hover:border-[var(--color-line-hover)] focus:outline-none focus:border-[var(--color-accent)] focus:ring-2 focus:ring-[var(--accent-soft)] disabled:opacity-50";

const fieldSizes: Record<FieldSize, string> = {
  sm: "h-[var(--control-h-sm)] px-2.5 py-1 text-xs",
  md: "h-[var(--control-h)] px-3 py-1.5 text-[13px]",
  auto: "min-h-[var(--control-h)] px-3 py-2 text-[13px]",
};

/** 表单控件基础类名。尺寸是必填的，没有"不带尺寸"的用法。 */
const fieldClass = (size: FieldSize) => cn(fieldBase, fieldSizes[size]);

export interface InputProps extends Omit<React.InputHTMLAttributes<HTMLInputElement>, "size"> {
  size?: ControlSize;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(
  ({ className, size = "md", ...props }, ref) => (
    <input ref={ref} className={cn(fieldClass(size), className)} {...props} />
  ),
);
Input.displayName = "Input";

/**
 * 数值输入框：隐藏浏览器原生 spinner，改用与设计令牌一致的自绘步进按钮。
 * 步进按钮不进入 Tab 序列——键盘用户直接用输入框自带的上下方向键即可。
 */
export function NumberInput({
  value,
  min,
  max,
  step = 1,
  onValueChange,
  className,
  inputClassName,
  size = "md",
  disabled,
  ...props
}: Omit<React.InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "type" | "size"> & {
  value: number;
  min: number;
  max: number;
  step?: number;
  onValueChange: (value: number) => void;
  inputClassName?: string;
  size?: ControlSize;
}) {
  const commit = (next: number) => onValueChange(Math.min(max, Math.max(min, next)));
  return (
    <div className={cn("relative", className)}>
      <input
        {...props}
        type="number"
        inputMode="numeric"
        value={String(value)}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        onChange={(event) => {
          const parsed = Number.parseInt(event.target.value, 10);
          if (Number.isFinite(parsed)) commit(parsed);
        }}
        className={cn(
          fieldClass(size),
          "pr-7 [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none",
          inputClassName,
        )}
      />
      <span className="pointer-events-none absolute inset-y-0 right-0 flex w-6 flex-col justify-center gap-px py-1">
        {[
          { key: "inc", delta: step, icon: <ChevronUp className="h-3 w-3" strokeWidth={2} aria-hidden /> },
          { key: "dec", delta: -step, icon: <ChevronDown className="h-3 w-3" strokeWidth={2} aria-hidden /> },
        ].map((item) => (
          <button
            key={item.key}
            type="button"
            tabIndex={-1}
            aria-hidden
            disabled={disabled}
            onClick={() => commit(value + item.delta)}
            className={cn(
              "pointer-events-auto flex flex-1 items-center justify-center rounded-[var(--radius-xs)] text-[var(--color-fg-faint)]",
              "transition-colors duration-[var(--dur-fast)] hover:bg-[var(--accent-soft)] hover:text-[var(--color-fg)]",
              "disabled:pointer-events-none disabled:opacity-40",
            )}
          >
            {item.icon}
          </button>
        ))}
      </span>
    </div>
  );
}

export const Textarea = forwardRef<
  HTMLTextAreaElement,
  React.TextareaHTMLAttributes<HTMLTextAreaElement>
>(({ className, ...props }, ref) => (
  <textarea ref={ref} className={cn(fieldClass("auto"), "resize-y leading-relaxed", className)} {...props} />
));
Textarea.displayName = "Textarea";

type SelectChangeEvent = { target: { value: string } };

interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

interface SelectPopoverLayout {
  right: number;
  top?: number;
  bottom?: number;
  minWidth: number;
  maxWidth: number;
  maxHeight: number;
  openUpward: boolean;
}

export interface SelectProps
  extends Omit<
    React.ButtonHTMLAttributes<HTMLButtonElement>,
    "children" | "onChange" | "value" | "defaultValue"
  > {
  value?: string;
  defaultValue?: string;
  onChange?: (event: SelectChangeEvent) => void;
  children: React.ReactNode;
  /** 打开时在选项上方显示搜索框，按 label/value 过滤，选项较多时（如字体、设备列表）适用。 */
  searchable?: boolean;
  searchPlaceholder?: string;
  /** 为触发器与下拉选项前缀渲染图标。 */
  renderOptionIcon?: (value: string) => React.ReactNode;
  size?: ControlSize;
}

function ChevronDownIcon({ open }: { open: boolean }) {
  return <ChevronDown className={cn("h-4 w-4 text-[var(--color-fg-subtle)] transition-transform duration-200", open && "rotate-180 text-[var(--color-fg-muted)]")} strokeWidth={1.8} aria-hidden />;
}

export function Select({
  className,
  children,
  value,
  defaultValue,
  onChange,
  disabled,
  name,
  id,
  searchable,
  searchPlaceholder,
  renderOptionIcon,
  size = "md",
  ...props
}: SelectProps) {
  const t = useT();
  const resolvedSearchPlaceholder = searchPlaceholder ?? t("common.select.searchPlaceholder");
  const generatedId = useId();
  const buttonId = id || generatedId;
  const listboxId = `${buttonId}-listbox`;
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  // 弹层挂载状态：打开时立即挂载，关闭时保留到离开动画结束再卸载
  const [rendered, setRendered] = useState(false);
  const [popoverLayout, setPopoverLayout] = useState<SelectPopoverLayout | null>(null);
  const [query, setQuery] = useState("");
  const [internalValue, setInternalValue] = useState(defaultValue || "");
  const selectedValue = value ?? internalValue;

  const options = useMemo<SelectOption[]>(() => {
    return Children.toArray(children)
      .filter(isValidElement)
      .map((child) => {
        const props = child.props as React.OptionHTMLAttributes<HTMLOptionElement>;
        const optionValue = props.value === undefined ? String(props.children ?? "") : String(props.value);
        return {
          value: optionValue,
          label: String(props.children ?? optionValue),
          disabled: props.disabled,
        };
      });
  }, [children]);

  // 当前值可能来自异步加载的列表（字体/设备），列表还没到位或值已不在列表里时，
  // 直接显示原始值而不是错误地回退成第一项。
  const selectedOption =
    options.find((option) => option.value === selectedValue) ||
    (selectedValue ? { value: selectedValue, label: selectedValue } : options[0]);

  const visibleOptions = useMemo(() => {
    if (!searchable || !query.trim()) return options;
    const q = query.trim().toLowerCase();
    return options.filter((option) => option.label.toLowerCase().includes(q) || option.value.toLowerCase().includes(q));
  }, [options, searchable, query]);
  const enabledOptions = visibleOptions.filter((option) => !option.disabled);

  useEffect(() => {
    if (selectedValue || !options[0]) return;
    setInternalValue(options[0].value);
  }, [options, selectedValue]);

  if (open && !rendered) setRendered(true);

  useEffect(() => {
    if (open || !rendered) return;
    const timer = window.setTimeout(() => setRendered(false), 180);
    return () => window.clearTimeout(timer);
  }, [open, rendered]);

  useEffect(() => {
    if (!open) return;

    // 只有触发按钮和列表本身算「里面」：设置行里按钮只有值那么宽，点同一行的空白处也要能收起。
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!buttonRef.current?.contains(target) && !popoverRef.current?.contains(target)) setOpen(false);
    };

    // 窗口失去焦点时收起：浮层的层级高于弹窗，开着的时候外部触发的弹窗会被它盖住。
    const close = () => setOpen(false);
    document.addEventListener("pointerdown", handlePointerDown);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("blur", close);
    };
  }, [open]);

  useEffect(() => {
    if (!open) {
      setQuery("");
      return;
    }
    if (!rendered || !searchable) return;
    const frame = window.requestAnimationFrame(() => searchInputRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, [open, rendered, searchable]);

  const measurePopover = useCallback(() => {
    // 宽度贴合最长的选项，至少和触发按钮一样宽；右边与按钮对齐（设置行里的值靠右）。
    const rect = buttonRef.current?.getBoundingClientRect();
    if (!rect) return;

    const viewportMargin = 8;
    const triggerGap = 6;
    const preferredHeight = searchable ? 366 : 312;
    const minimumUsefulHeight = searchable ? 154 : 110;
    const spaceBelow = Math.max(0, window.innerHeight - rect.bottom - viewportMargin - triggerGap);
    const spaceAbove = Math.max(0, rect.top - viewportMargin - triggerGap);
    // 下方只要还能容纳搜索框和少量结果就优先向下；确实局促时才改为向上。
    const openUpward = spaceBelow < minimumUsefulHeight && spaceAbove > spaceBelow;
    const availableHeight = openUpward ? spaceAbove : spaceBelow;
    const maxHeight = Math.min(preferredHeight, availableHeight);

    const nextLayout: SelectPopoverLayout = {
      right: window.innerWidth - rect.right,
      top: openUpward ? undefined : rect.bottom + triggerGap,
      bottom: openUpward ? window.innerHeight - rect.top + triggerGap : undefined,
      minWidth: rect.width,
      maxWidth: Math.max(rect.width, rect.right - viewportMargin),
      maxHeight,
      openUpward,
    };
    setPopoverLayout((prev) => (
      prev
      && prev.right === nextLayout.right
      && prev.top === nextLayout.top
      && prev.bottom === nextLayout.bottom
      && prev.minWidth === nextLayout.minWidth
      && prev.maxWidth === nextLayout.maxWidth
      && prev.maxHeight === nextLayout.maxHeight
      && prev.openUpward === nextLayout.openUpward
        ? prev
        : nextLayout
    ));
  }, [searchable]);

  useEffect(() => {
    if (!open) return;
    measurePopover();
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && popoverRef.current?.contains(event.target)) return;
      measurePopover();
    };
    window.addEventListener("resize", measurePopover);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("resize", measurePopover);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [measurePopover, open]);

  const openDropdown = () => {
    measurePopover();
    setOpen(true);
  };

  const toggleDropdown = () => {
    if (!open) openDropdown();
    else setOpen(false);
  };

  const commitValue = (nextValue: string, close = true) => {
    if (disabled) return;
    if (value === undefined) setInternalValue(nextValue);
    onChange?.({ target: { value: nextValue } });
    if (close) setOpen(false);
  };

  const moveSelection = (direction: 1 | -1) => {
    if (enabledOptions.length === 0) return;
    const currentIndex = enabledOptions.findIndex((option) => option.value === selectedOption?.value);
    const nextIndex = currentIndex < 0 ? 0 : (currentIndex + direction + enabledOptions.length) % enabledOptions.length;
    commitValue(enabledOptions[nextIndex].value, false);
  };

  const handleListKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    if (disabled || isImeComposing(event)) return;

    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) openDropdown();
      else moveSelection(event.key === "ArrowDown" ? 1 : -1);
      return;
    }

    if (event.key === "Enter") {
      event.preventDefault();
      if (open && searchable) {
        const activeInList = enabledOptions.find((option) => option.value === selectedOption?.value);
        const target = activeInList ?? enabledOptions[0];
        if (target) commitValue(target.value);
      } else {
        toggleDropdown();
      }
      return;
    }

    if (event.key === " " && !searchable) {
      event.preventDefault();
      toggleDropdown();
      return;
    }

    if (event.key === "Escape") {
      event.preventDefault();
      setOpen(false);
      buttonRef.current?.focus();
    }
  };

  return (
    <div ref={rootRef} className={cn("relative w-full", className)}>
      {name && <input type="hidden" name={name} value={selectedOption?.value || ""} />}
      <button
        ref={buttonRef}
        id={buttonId}
        type="button"
        className={cn(
          fieldClass(size),
          "ui-value-control flex items-center justify-between gap-3 pr-3 text-left",
          "hover:border-[var(--color-fg-faint)] hover:bg-[var(--color-surface-hover)]",
          open && "border-[var(--accent-ring)] bg-[var(--color-surface-hover)]",
          disabled && "cursor-not-allowed opacity-50",
        )}
        disabled={disabled}
        role="combobox"
        aria-controls={listboxId}
        aria-expanded={open}
        aria-haspopup="listbox"
        aria-activedescendant={selectedOption ? `${listboxId}-${selectedOption.value}` : undefined}
        onClick={toggleDropdown}
        onKeyDown={handleListKeyDown}
        {...props}
      >
        <span className="flex min-w-0 items-center gap-2">
          {selectedOption && renderOptionIcon?.(selectedOption.value)}
          <span className="min-w-0 truncate">{selectedOption?.label || t("common.select.placeholder")}</span>
        </span>
        <ChevronDownIcon open={open} />
      </button>

      {rendered && popoverLayout && createPortal(
        <div
          ref={popoverRef}
          id={listboxId}
          role="listbox"
          aria-labelledby={buttonId}
          data-state={open ? "open" : "closed"}
          onAnimationEnd={(event) => {
            if (event.target === event.currentTarget && !open) setRendered(false);
          }}
          style={{
            right: popoverLayout.right,
            top: popoverLayout.top,
            bottom: popoverLayout.bottom,
            width: "max-content",
            minWidth: popoverLayout.minWidth,
            maxWidth: popoverLayout.maxWidth,
            maxHeight: popoverLayout.maxHeight,
            transformOrigin: popoverLayout.openUpward ? "bottom" : "top",
          }}
          className={cn(
            "dropdown-menu-panel fixed z-[var(--z-portal-popover)] flex overflow-hidden rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] shadow-[var(--shadow-popover)]",
            popoverLayout.openUpward ? "flex-col-reverse" : "flex-col",
          )}
        >
          {searchable && (
            <div className={cn(
              "shrink-0 p-1",
              popoverLayout.openUpward
                ? "border-t border-[var(--color-line)]"
                : "border-b border-[var(--color-line)]",
            )}>
              <input
                ref={searchInputRef}
                type="text"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={handleListKeyDown}
                placeholder={resolvedSearchPlaceholder}
                className="w-full rounded-[var(--radius-xs)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-2.5 py-1 text-[13px] text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] focus:outline-none focus:border-[var(--accent-ring)]"
              />
            </div>
          )}
          <div className="min-h-0 flex-1 overflow-auto p-1">
            {visibleOptions.length === 0 && (
              <div className="px-3 py-2 text-[13px] text-[var(--color-fg-subtle)]">{t("common.select.noMatches")}</div>
            )}
            {visibleOptions.map((option) => {
              const selected = option.value === selectedOption?.value;
              return (
                <button
                  key={option.value}
                  id={`${listboxId}-${option.value}`}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  disabled={option.disabled}
                  onClick={() => commitValue(option.value)}
                  className={cn(
                    "flex min-h-8 w-full cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-[13px] transition-colors",
                    selected
                      ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                      : "text-[var(--color-fg-muted)] hover:bg-[var(--accent-soft)] hover:text-[var(--color-fg)]",
                    option.disabled && "cursor-not-allowed opacity-40",
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    {renderOptionIcon?.(option.value)}
                    <span className="min-w-0 truncate">{option.label}</span>
                  </span>
                  {selected && <span className="h-1.5 w-1.5 rounded-full bg-current" aria-hidden />}
                </button>
              );
            })}
          </div>
        </div>,
        document.body,
      )}
    </div>
  );
}
