import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, LayoutGrid, Search, Sparkles } from "lucide-react";
import { Input } from "@/components/ui/Input";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { t, useT } from "@/i18n";
import {
  asrModelModeLabel,
  type AsrModelMode,
} from "@/features/asr/modelRegistry";
import { useProviderStore } from "@/store/useProviderStore";
import type { ModelPrice } from "./pricing";
import { orderModelSources, useProviderOrderStore } from "./providerOrder";

export interface ModelPickerOption {
  value: string;
  label: string;
  triggerLabel?: string;
  providerId?: string;
  providerLabel?: string;
  filterProviderId?: string;
  filterProviderLabel?: string;
  mode?: AsrModelMode;
  price?: ModelPrice;
  badge?: string;
}

interface PickerLayout {
  left: number;
  top?: number;
  bottom?: number;
  width: number;
  height: number;
  openUpward: boolean;
}

export interface ModelPickerTriggerProps {
  ref: React.Ref<HTMLButtonElement>;
  id: string;
  open: boolean;
  disabled?: boolean;
  panelId: string;
  toggle: () => void;
  openPanel: () => void;
  closeAndFocus: () => void;
}

export interface ModelPickerProps {
  value: string;
  options: readonly ModelPickerOption[];
  onChange: (value: string) => void;
  id?: string;
  disabled?: boolean;
  className?: string;
  "aria-label"?: string;
  panelLabel?: string;
  searchPlaceholder?: string;
  placeholder?: string;
  /** 当前 value 不在可选列表中时展示的人类可读文案，避免暴露内部编码值。 */
  fallbackLabel?: string;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  renderTrigger?: (props: ModelPickerTriggerProps) => React.ReactNode;
  notice?: React.ReactNode;
  footer?: React.ReactNode;
}

const optionProviderId = (option: ModelPickerOption) => option.filterProviderId || option.providerId || "other";
const optionProviderLabel = (option: ModelPickerOption) => option.filterProviderLabel || option.providerLabel || t("models.common.other");

interface OptionGroup {
  id: string;
  label: string;
  options: ModelPickerOption[];
}

/** 按供应商分组：特殊「默认」项始终置顶，其余组按模型来源顺序排列，组内模型顺序沿用传入顺序。 */
function groupByProvider(
  options: readonly ModelPickerOption[],
  sourceOrder: readonly string[],
): OptionGroup[] {
  const groups = new Map<string, OptionGroup>();
  options.forEach((option) => {
    const id = optionProviderId(option);
    const group = groups.get(id) ?? { id, label: optionProviderLabel(option), options: [] };
    group.options.push(option);
    groups.set(id, group);
  });
  const all = Array.from(groups.values());
  const pinned = all.filter((group) => group.id === "default");
  const sortable = all.filter((group) => group.id !== "default");
  return [
    ...pinned,
    ...orderModelSources(sortable, sourceOrder, (group) => group.id, (group) => group.label),
  ];
}

export function ModelPicker({
  value,
  options,
  onChange,
  id,
  disabled,
  className,
  "aria-label": ariaLabel,
  panelLabel,
  searchPlaceholder,
  placeholder,
  fallbackLabel,
  open: controlledOpen,
  onOpenChange,
  renderTrigger,
  notice,
  footer,
}: ModelPickerProps) {
  const tr = useT();
  const resolvedPanelLabel = panelLabel ?? tr("models.picker.selectModel");
  const resolvedSearchPlaceholder = searchPlaceholder ?? tr("models.picker.searchPlaceholder");
  const resolvedPlaceholder = placeholder ?? tr("models.picker.placeholder");
  const strippedPanelLabel = resolvedPanelLabel.replace(/^(?:选择|Select\s+)/iu, "");
  const modeFilters: Array<TabItem<"all" | AsrModelMode>> = [
    { key: "all", label: tr("models.common.all") },
    { key: "realtime", label: tr("models.mode.realtime") },
    { key: "nonRealtime", label: tr("models.mode.nonRealtime") },
  ];
  const generatedId = useId();
  const buttonId = id || generatedId;
  const panelId = `${buttonId}-model-panel`;
  const listboxId = `${buttonId}-model-listbox`;
  const buttonRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listboxRef = useRef<HTMLDivElement>(null);
  const selectedOptionRef = useRef<HTMLButtonElement>(null);
  const shouldPositionSelectedRef = useRef(false);
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const open = controlledOpen ?? uncontrolledOpen;
  const setOpen = useCallback(
    (next: boolean | ((current: boolean) => boolean)) => {
      const resolved = typeof next === "function" ? next(open) : next;
      if (controlledOpen === undefined) setUncontrolledOpen(resolved);
      onOpenChange?.(resolved);
    },
    [controlledOpen, onOpenChange, open],
  );
  const [rendered, setRendered] = useState(false);
  const [layout, setLayout] = useState<PickerLayout | null>(null);
  const [query, setQuery] = useState("");
  const [mode, setMode] = useState<"all" | AsrModelMode>("all");
  const [providerId, setProviderId] = useState("all");

  const sourceOrder = useProviderOrderStore((state) => state.order);
  const storedProfiles = useProviderStore((state) => state.profiles);
  const profileById = useMemo(
    () => new Map(storedProfiles.map((profile) => [profile.id, profile])),
    [storedProfiles],
  );
  const renderSourceIcon = (id: string) => {
    if (id === "all") return <LayoutGrid className="h-3.5 w-3.5 shrink-0 text-[var(--color-fg-subtle)]" strokeWidth={1.6} aria-hidden />;
    if (id === "default") return <Sparkles className="h-3.5 w-3.5 shrink-0 text-[var(--color-fg-subtle)]" strokeWidth={1.6} aria-hidden />;
    return <ProviderIcon provider={profileById.get(id) ?? id} className="h-3.5 w-3.5" />;
  };
  const selected = options.find((option) => option.value === value);
  const triggerIconTarget = useMemo(() => {
    if (!selected) return null;
    const sourceId = selected.filterProviderId === "local" ? "local" : selected.providerId;
    if (!sourceId || sourceId === "default" || sourceId === "none" || sourceId === "all" || sourceId === "other") {
      return null;
    }
    return sourceId === "local" ? "local" : (profileById.get(sourceId) ?? sourceId);
  }, [profileById, selected]);
  const triggerText = selected?.triggerLabel
    || selected?.label
    || fallbackLabel
    || (value && !value.startsWith("[") ? value : "")
    || (value ? tr("models.picker.modelDisabled") : resolvedPlaceholder);
  const unavailableSelection = Boolean(value) && !selected;
  const supportsModeFilter = options.some((option) => Boolean(option.mode));
  // 左栏按搜索与识别方式过滤后的结果计数；选中某家时右侧只列这一家。
  const groups = useMemo(() => {
    const normalizedQuery = query.trim().toLocaleLowerCase();
    return groupByProvider(options.filter((option) => {
      if (supportsModeFilter && mode !== "all" && option.mode !== mode) return false;
      if (!normalizedQuery) return true;
      return [option.label, optionProviderLabel(option), option.value]
        .some((text) => text.toLocaleLowerCase().includes(normalizedQuery));
    }), sourceOrder);
  }, [mode, options, query, sourceOrder, supportsModeFilter]);
  const providers = useMemo(() => groupByProvider(options, sourceOrder), [options, sourceOrder]);
  const visibleGroups = providerId === "all" ? groups : groups.filter((group) => group.id === providerId);
  const matchCount = (id: string) => groups.find((group) => group.id === id)?.options.length ?? 0;
  const totalCount = groups.reduce((sum, group) => sum + group.options.length, 0);

  const measurePanel = useCallback(() => {
    const rect = buttonRef.current?.getBoundingClientRect();
    if (!rect) return;
    const viewportMargin = 8;
    const triggerGap = 6;
    const availableWidth = Math.max(280, window.innerWidth - viewportMargin * 2);
    const width = Math.min(640, availableWidth);
    // 触发按钮通常在行的右侧，面板右缘与它对齐、向左展开。
    const left = Math.min(
      Math.max(viewportMargin, rect.right - width),
      Math.max(viewportMargin, window.innerWidth - width - viewportMargin),
    );
    const spaceBelow = Math.max(0, window.innerHeight - rect.bottom - viewportMargin - triggerGap);
    const spaceAbove = Math.max(0, rect.top - viewportMargin - triggerGap);
    const preferredHeight = 440;
    const openUpward = spaceBelow >= preferredHeight
      ? false
      : spaceAbove >= preferredHeight || spaceAbove > spaceBelow;
    const availableHeight = openUpward ? spaceAbove : spaceBelow;
    const nextLayout = {
      left,
      top: openUpward ? undefined : rect.bottom + triggerGap,
      bottom: openUpward ? window.innerHeight - rect.top + triggerGap : undefined,
      width,
      height: Math.max(180, Math.min(preferredHeight, availableHeight)),
      openUpward,
    };
    setLayout((prev) => (
      prev
      && prev.left === nextLayout.left
      && prev.top === nextLayout.top
      && prev.bottom === nextLayout.bottom
      && prev.width === nextLayout.width
      && prev.height === nextLayout.height
      && prev.openUpward === nextLayout.openUpward
        ? prev
        : nextLayout
    ));
  }, []);

  useEffect(() => {
    if (!open) return;
    shouldPositionSelectedRef.current = true;
    setRendered(true);
    measurePanel();
    const frame = window.requestAnimationFrame(() => searchRef.current?.focus());
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && panelRef.current?.contains(event.target)) return;
      measurePanel();
    };
    window.addEventListener("resize", measurePanel);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.cancelAnimationFrame(frame);
      window.removeEventListener("resize", measurePanel);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [measurePanel, open]);

  // 打开时把已选项滚到列表中间。
  useLayoutEffect(() => {
    if (!open || !rendered || !layout || !shouldPositionSelectedRef.current) return;
    shouldPositionSelectedRef.current = false;
    const listbox = listboxRef.current;
    const selectedOption = selectedOptionRef.current;
    if (!listbox || !selectedOption) return;
    listbox.scrollTop = Math.max(
      0,
      selectedOption.offsetTop
        - listbox.offsetTop
        - (listbox.clientHeight - selectedOption.offsetHeight) / 2,
    );
  }, [layout, open, rendered]);

  useEffect(() => {
    if (open || rendered) return;
    setQuery("");
    setMode("all");
    setProviderId("all");
  }, [open, rendered]);

  useEffect(() => {
    if (open || !rendered) return;
    const fallback = window.setTimeout(() => setRendered(false), 220);
    return () => window.clearTimeout(fallback);
  }, [open, rendered]);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!buttonRef.current?.contains(target) && !panelRef.current?.contains(target)) setOpen(false);
    };
    // 窗口失去焦点时收起：面板的层级高于弹窗，开着的时候双击安装包弹出的确认框会被它盖住。
    const close = () => setOpen(false);
    document.addEventListener("pointerdown", handlePointerDown);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("blur", close);
    };
  }, [open, setOpen]);

  const closeAndFocus = () => {
    setOpen(false);
    buttonRef.current?.focus();
  };
  const toggle = () => setOpen((current) => !current);
  const openPanel = () => setOpen(true);
  const commit = (nextValue: string) => {
    onChange(nextValue);
    setOpen(false);
  };

  const portal = rendered && layout && createPortal(
        <div
          ref={panelRef}
          id={panelId}
          role="dialog"
          aria-label={resolvedPanelLabel}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              closeAndFocus();
            }
          }}
          onAnimationEnd={(event) => {
            if (event.currentTarget === event.target && !open) setRendered(false);
          }}
          data-side={layout.openUpward ? "top" : "bottom"}
          data-state={open ? "open" : "closed"}
          style={{
            left: layout.left,
            top: layout.top,
            bottom: layout.bottom,
            width: layout.width,
            height: layout.height,
            transformOrigin: layout.openUpward ? "bottom" : "top",
          }}
          className={cn(
            "model-picker-panel fixed z-[var(--z-portal-popover)] flex flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] shadow-[var(--shadow-popover)]",
            !open && "pointer-events-none",
          )}
        >
          <div className="flex shrink-0 items-center gap-2 border-b border-[var(--color-line)] p-3">
            <div className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
              <Input
                ref={searchRef}
                value={query}
                aria-label={tr("models.picker.searchAria", { target: strippedPanelLabel })}
                placeholder={resolvedSearchPlaceholder}
                onChange={(event) => setQuery(event.target.value)}
                className="pl-9"
              />
            </div>
            {supportsModeFilter && (
              <Tabs<"all" | AsrModelMode> variant="view" ariaLabel={tr("models.picker.filterByMode")} tabs={modeFilters} active={mode} onChange={setMode} />
            )}
          </div>

          {notice && (
            <div className="shrink-0 border-b border-[var(--color-line)] bg-[color-mix(in_srgb,var(--color-warn)_8%,transparent)] px-3.5 py-2 text-xs leading-relaxed text-[var(--color-warn)]">
              {notice}
            </div>
          )}

          <div className="flex min-h-0 flex-1">
            <div role="group" aria-label={tr("models.picker.filterByProvider")} className="w-40 shrink-0 overflow-y-auto border-r border-[var(--color-line)] p-2">
              {[{ id: "all", label: tr("models.common.all"), count: totalCount }, ...providers.map((provider) => ({ ...provider, count: matchCount(provider.id) }))]
                .map((item) => (
                  <button
                    key={item.id}
                    type="button"
                    aria-label={tr(item.count === 1 ? "models.picker.providerCountAriaOne" : "models.picker.providerCountAria", { label: item.label, count: item.count })}
                    aria-pressed={providerId === item.id}
                    onClick={() => {
                      setProviderId(item.id);
                      if (listboxRef.current) listboxRef.current.scrollTop = 0;
                    }}
                    className={cn(
                      "flex h-[var(--control-h)] w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-sm)] px-2.5 text-left text-[13px] transition-colors duration-[var(--dur-fast)]",
                      providerId === item.id
                        ? "bg-[var(--color-surface-hover)] font-medium text-[var(--color-fg)]"
                        : "text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                      item.count === 0 && providerId !== item.id && "opacity-50",
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      {renderSourceIcon(item.id)}
                      <span className="min-w-0 truncate">{item.label}</span>
                    </span>
                    <span className="shrink-0 text-xs tabular-nums text-[var(--color-fg-subtle)]">{item.count}</span>
                  </button>
                ))}
            </div>

            <div
              ref={listboxRef}
              id={listboxId}
              role="listbox"
              aria-label={strippedPanelLabel}
              className="min-h-0 flex-1 overflow-y-auto px-2 pb-2"
            >
              {visibleGroups.length === 0 && (
                <div className="px-3 py-8 text-center text-sm text-[var(--color-fg-subtle)]">{tr("models.picker.noMatchingModels")}</div>
              )}
              {visibleGroups.map((group) => (
                <div
                  key={group.id}
                  role="group"
                  aria-label={group.label}
                  className="border-t border-[var(--color-line)] pb-1 first:border-t-0"
                >
                  <div
                    aria-hidden
                    className="flex items-center justify-between gap-3 px-3 pb-1.5 pt-3 text-xs font-medium text-[var(--color-fg-subtle)]"
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      {renderSourceIcon(group.id)}
                      <span className="min-w-0 truncate">{group.label}</span>
                    </span>
                    {group.options.some((option) => option.price?.perMillionTokens) && (
                      <span className="shrink-0">{tr("models.price.perMillionTokens")}</span>
                    )}
                  </div>
                  {group.options.map((option) => {
                    const isSelected = option.value === value;
                    return (
                      <button
                        key={option.value}
                        ref={isSelected ? selectedOptionRef : undefined}
                        type="button"
                        role="option"
                        aria-label={option.label}
                        aria-selected={isSelected}
                        title={option.label}
                        onClick={() => commit(option.value)}
                        className={cn(
                          "flex h-9 w-full cursor-pointer items-center gap-3 rounded-[var(--radius-sm)] px-2.5 text-left text-[13px] transition-colors duration-[var(--dur-fast)]",
                          isSelected
                            ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                            : "text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                        )}
                      >
                        <span className="min-w-0 flex-1 truncate">{option.label}</span>
                        {option.price && (
                          <span className={cn("shrink-0 text-xs tabular-nums", !isSelected && "text-[var(--color-fg-subtle)]")}>
                            {option.price.text}
                          </span>
                        )}
                        {option.mode && (
                          <span className={cn("shrink-0 rounded-[var(--radius-xs)] border px-1.5 py-0.5 text-[11px]", isSelected ? "border-current" : "border-[var(--color-line)] text-[var(--color-fg-subtle)]")}>
                            {asrModelModeLabel(option.mode)}
                          </span>
                        )}
                        {option.badge && (
                          <span className={cn("shrink-0 rounded-[var(--radius-xs)] border px-1.5 py-0.5 text-[10px] font-medium tracking-wide", isSelected ? "border-current" : "border-[var(--color-line)] text-[var(--color-fg-subtle)]")}>
                            {option.badge}
                          </span>
                        )}
                      </button>
                    );
                  })}
                </div>
              ))}
            </div>
          </div>

          {footer && (
            <div className="shrink-0 border-t border-[var(--color-line)] px-2.5 py-2">
              {footer}
            </div>
          )}
        </div>,
        document.body,
      );

  if (renderTrigger) {
    return (
      <>
        {renderTrigger({
          ref: buttonRef,
          id: buttonId,
          open,
          disabled,
          panelId,
          toggle,
          openPanel,
          closeAndFocus,
        })}
        {portal}
      </>
    );
  }

  return (
    <div className={cn("relative w-full", className)}>
      <button
        ref={buttonRef}
        id={buttonId}
        type="button"
        role="combobox"
        aria-label={ariaLabel}
        aria-controls={panelId}
        aria-expanded={open}
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={toggle}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "Enter" || event.key === " ") {
            event.preventDefault();
            openPanel();
          } else if (event.key === "Escape") closeAndFocus();
        }}
        className={cn(
          "ui-value-control flex h-[var(--control-h)] w-full cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-3 py-1.5 text-left text-[13px] text-[var(--color-fg)] transition-colors duration-[var(--dur-fast)]",
          "hover:border-[var(--color-line-hover)] hover:bg-[var(--color-surface-hover)] focus:outline-none focus:border-[var(--accent-ring)]",
          open && "border-[var(--accent-ring)] bg-[var(--color-surface-hover)]",
          disabled && "cursor-not-allowed opacity-50",
        )}
      >
        <span className="flex min-w-0 items-center gap-2">
          {triggerIconTarget && (
            <ProviderIcon
              provider={triggerIconTarget}
              className="h-[15px] w-[15px] text-[var(--color-fg-subtle)]"
            />
          )}
          <span className={cn("min-w-0 truncate", unavailableSelection && "text-[var(--color-fg-subtle)]")}>
            {triggerText}
          </span>
        </span>
        <ChevronDown
          className={cn("h-4 w-4 shrink-0 text-[var(--color-fg-subtle)] transition-transform", open && "rotate-180")}
          aria-hidden
        />
      </button>
      {portal}
    </div>
  );
}
