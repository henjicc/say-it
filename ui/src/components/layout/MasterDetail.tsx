import { Fragment, useEffect, useRef, useState } from "react";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { ScrollFade } from "@/components/ui/ScrollFade";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { WindowDragStrip } from "./WindowDragStrip";

/**
 * 专业模式页面骨架：中间一栏是本页的分类列表，右侧检查器展示
 * 选中条目的设置。两栏各自滚动。检查器内容默认限宽居中；wide 用于字幕编辑器这类需要铺满的内容。
 * 传入 activeKey（及可选 keyOrder）时，右侧检查器自动应用与简易模式一致的纵向 CrossSlide 过渡。
 */
export function MasterDetail({
  title,
  titleRight,
  list,
  listFooter,
  activeKey,
  keyOrder,
  wide = false,
  embedded = false,
  children,
}: {
  title: React.ReactNode;
  titleRight?: React.ReactNode;
  list: React.ReactNode;
  listFooter?: React.ReactNode;
  activeKey?: string;
  keyOrder?: readonly string[];
  wide?: boolean;
  embedded?: boolean;
  children: React.ReactNode;
}) {
  const [prevKey, setPrevKey] = useState(activeKey);
  const [direction, setDirection] = useState<SlideDirection>(0);
  if (activeKey !== undefined && prevKey !== undefined && activeKey !== prevKey) {
    const prevIdx = keyOrder ? keyOrder.indexOf(prevKey) : -1;
    const nextIdx = keyOrder ? keyOrder.indexOf(activeKey) : -1;
    setPrevKey(activeKey);
    setDirection(prevIdx >= 0 && nextIdx >= 0 ? (nextIdx > prevIdx ? 1 : -1) : 0);
  } else if (activeKey !== prevKey) {
    setPrevKey(activeKey);
  }

  const inspector = (
    <ScrollFade as="main" className="h-full min-w-0 flex-1" viewportClassName="px-10 pt-5 pb-10">
      <div className={cn("w-full", !wide && "mx-auto max-w-[var(--inspector-max-w)]")}>{children}</div>
    </ScrollFade>
  );

  return (
    <div className="flex min-h-0 flex-1">
      <section className="flex w-[var(--list-col-w)] flex-none flex-col border-r border-[var(--color-line)] bg-[var(--color-bg)]">
        {!embedded && <WindowDragStrip />}
        <div className="flex min-h-0 flex-1 flex-col px-3 pt-5 pb-4">
          <div className="flex h-7 items-center justify-between gap-2 px-2">
            <h1 className="text-[14.5px] font-semibold tracking-tight text-[var(--color-fg)]">{title}</h1>
            {titleRight}
          </div>
          <ScrollFade className="mt-3 flex-1">{list}</ScrollFade>
          {listFooter && <div className="mt-3 flex flex-none gap-2 [&>*]:flex-1">{listFooter}</div>}
        </div>
      </section>
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
        {!embedded && <WindowDragStrip />}
        {activeKey !== undefined ? (
          <CrossSlide
            activeKey={activeKey}
            direction={direction}
            axis="y"
            layout="fill"
            surfaceClassName="bg-[var(--color-bg)]"
          >
            {inspector}
          </CrossSlide>
        ) : (
          inspector
        )}
      </div>
    </div>
  );
}

/** 检查器标题行：标题 + 右侧开关或操作。 */
export function InspectorHeader({ title, right, className }: { title: React.ReactNode; right?: React.ReactNode; className?: string }) {
  return (
    <div className={cn("mb-5 flex min-h-8 items-center justify-between gap-3", className)}>
      <h2 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">{title}</h2>
      {right && <div className="flex items-center gap-2">{right}</div>}
    </div>
  );
}

/** 检查器内容：分组之间统一 28px 呼吸留白，保持纯留白无线节奏。 */
export function InspectorBody({ children, className }: { children: React.ReactNode; className?: string }) {
  return <div className={cn("flex flex-col gap-7", className)}>{children}</div>;
}

export interface NodeItem<K extends string> {
  key: K;
  label: string;
  icon: React.ReactNode;
  /** 可整体关闭的条目处于关闭状态时，在行尾标出。 */
  off?: boolean;
  /** 行尾轻量数字/计数标签（例如已启用方案数）。 */
  badge?: string;
  /** 名称旁的轻量标签（例如 Beta），不受 off 状态影响。 */
  tag?: string;
  /** 与上一条之间画分隔线，区分不同性质的条目。 */
  dividerBefore?: boolean;
  /** 本条之前的小标题，标出一组同类条目；可带一个操作按钮。 */
  headingBefore?: { label: string; action?: React.ReactNode };
  /** 行尾状态点：已配置为实心点，尚未配置为空心圈。 */
  status?: { tone: "ok" | "unset"; label: string };
  /** 同组内的条目支持鼠标按住上下拖动排序。 */
  draggableGroup?: string;
}

const STATUS_DOT: Record<NonNullable<NodeItem<string>["status"]>["tone"], string> = {
  ok: "bg-[var(--color-ok)]",
  unset: "border border-[var(--color-fg-faint)]",
};

const DRAG_THRESHOLD_PX = 4;

interface DragSession<K extends string> {
  group: string;
  key: K;
  fromIndex: number;
  startY: number;
  active: boolean;
  dropIndex: number;
}

/** 中栏分类列表：单行、图标 + 名称。条目顺序即使用顺序；支持按组拖动重排。 */
export function NodeList<K extends string>({
  items,
  active,
  onSelect,
  onReorder,
  ariaLabel,
}: {
  items: NodeItem<K>[];
  active: K;
  onSelect: (key: K) => void;
  onReorder?: (group: string, orderedKeys: K[]) => void;
  ariaLabel: string;
}) {
  const t = useT();
  const itemRefs = useRef(new Map<string, HTMLButtonElement>());
  const dragRef = useRef<DragSession<K> | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const suppressClickRef = useRef(false);
  const itemsRef = useRef(items);
  itemsRef.current = items;
  const onReorderRef = useRef(onReorder);
  onReorderRef.current = onReorder;

  const [dragVisual, setDragVisual] = useState<{
    group: string;
    key: K;
    fromIndex: number;
    dropIndex: number;
  } | null>(null);

  useEffect(() => () => {
    dragCleanupRef.current?.();
    document.body.style.cursor = "";
  }, []);

  const startPointerDrag = (event: React.PointerEvent<HTMLButtonElement>, item: NodeItem<K>) => {
    if (!item.draggableGroup || !onReorderRef.current || event.button !== 0) return;
    const group = item.draggableGroup;
    const groupKeys = itemsRef.current
      .filter((entry) => entry.draggableGroup === group)
      .map((entry) => entry.key);
    const fromIndex = groupKeys.indexOf(item.key);
    if (fromIndex < 0 || groupKeys.length <= 1) return;

    dragRef.current = {
      group,
      key: item.key,
      fromIndex,
      startY: event.clientY,
      active: false,
      dropIndex: fromIndex,
    };

    const computeDropIndex = (clientY: number) => {
      const currentKeys = itemsRef.current
        .filter((entry) => entry.draggableGroup === group)
        .map((entry) => entry.key);
      let nextDrop = currentKeys.length;
      for (let i = 0; i < currentKeys.length; i += 1) {
        const el = itemRefs.current.get(currentKeys[i]);
        if (!el) continue;
        const rect = el.getBoundingClientRect();
        if (clientY < rect.top + rect.height / 2) {
          nextDrop = i;
          break;
        }
      }
      return nextDrop;
    };

    const onMove = (moveEvent: PointerEvent) => {
      const session = dragRef.current;
      if (!session) return;
      let activatedNow = false;
      if (!session.active) {
        if (Math.abs(moveEvent.clientY - session.startY) < DRAG_THRESHOLD_PX) return;
        session.active = true;
        activatedNow = true;
        document.body.style.cursor = "grabbing";
      }
      const nextDrop = computeDropIndex(moveEvent.clientY);
      if (activatedNow || nextDrop !== session.dropIndex) {
        session.dropIndex = nextDrop;
        setDragVisual({
          group: session.group,
          key: session.key,
          fromIndex: session.fromIndex,
          dropIndex: nextDrop,
        });
      }
    };

    const finish = (commit: boolean) => {
      dragCleanupRef.current = null;
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      document.body.style.cursor = "";
      const session = dragRef.current;
      dragRef.current = null;
      setDragVisual(null);
      if (!session?.active) return;
      // 拖动结束时吞掉紧随其后的 click，避免误触发其他交互。
      suppressClickRef.current = true;
      window.setTimeout(() => {
        suppressClickRef.current = false;
      }, 0);
      if (!commit) return;
      const currentKeys = itemsRef.current
        .filter((entry) => entry.draggableGroup === session.group)
        .map((entry) => entry.key);
      const from = currentKeys.indexOf(session.key);
      if (from < 0) return;
      const insertAt = session.dropIndex > from ? session.dropIndex - 1 : session.dropIndex;
      if (insertAt === from) return;
      const reordered = [...currentKeys];
      const [moved] = reordered.splice(from, 1);
      reordered.splice(insertAt, 0, moved);
      onReorderRef.current?.(session.group, reordered);
    };

    const onUp = () => finish(true);
    const onCancel = () => finish(false);

    dragCleanupRef.current?.();
    dragCleanupRef.current = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      dragRef.current = null;
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  };

  // 为每个可拖动组记录组内序号，便于在目标插入位置精准画指示线而不改变列表高度。
  const groupCounters = new Map<string, number>();
  const groupTotals = new Map<string, number>();
  for (const item of items) {
    if (item.draggableGroup) {
      groupTotals.set(item.draggableGroup, (groupTotals.get(item.draggableGroup) ?? 0) + 1);
    }
  }

  return (
    <div role="list" aria-label={ariaLabel} className="flex flex-col gap-0.5">
      {items.map((item) => {
        const selected = item.key === active;
        const group = item.draggableGroup;
        const groupIndex = group ? (groupCounters.get(group) ?? 0) : -1;
        if (group) groupCounters.set(group, groupIndex + 1);
        const groupTotal = group ? (groupTotals.get(group) ?? 0) : 0;
        const isDraggingThis = Boolean(dragVisual && dragVisual.key === item.key);
        const wouldMove = Boolean(
          dragVisual
            && dragVisual.dropIndex !== dragVisual.fromIndex
            && dragVisual.dropIndex !== dragVisual.fromIndex + 1,
        );
        const showTopIndicator = Boolean(
          group && dragVisual && wouldMove && dragVisual.group === group && dragVisual.dropIndex === groupIndex,
        );
        const showBottomIndicator = Boolean(
          group && dragVisual && wouldMove && dragVisual.group === group
            && groupIndex === groupTotal - 1
            && dragVisual.dropIndex === groupTotal,
        );

        return (
          <Fragment key={item.key}>
            {item.dividerBefore && <span aria-hidden className="mx-2 my-1.5 h-px bg-[var(--color-line)]" />}
            {item.headingBefore && (
              <div role="listitem" className="mt-3 flex h-6 items-center justify-between px-2.5 text-xs text-[var(--color-fg-faint)]">
                <span>{item.headingBefore.label}</span>
                {item.headingBefore.action}
              </div>
            )}
            <div className="relative">
              {showTopIndicator && (
                <span
                  aria-hidden
                  className="pointer-events-none absolute inset-x-2 -top-[2px] z-10 h-[2px] rounded-full bg-[var(--color-accent)]"
                />
              )}
              <button
                ref={(el) => {
                  if (el) itemRefs.current.set(item.key, el);
                  else itemRefs.current.delete(item.key);
                }}
                type="button"
                role="listitem"
                aria-current={selected ? "true" : undefined}
                data-dragging={isDraggingThis ? "true" : undefined}
                onPointerDown={(event) => startPointerDrag(event, item)}
                onClick={() => {
                  if (suppressClickRef.current) return;
                  onSelect(item.key);
                }}
                className={cn(
                  "flex h-[34px] w-full items-center gap-2.5 rounded-[var(--radius-sm)] border px-2.5 text-left transition-colors duration-[var(--dur-fast)]",
                  "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                  dragVisual ? "cursor-grabbing" : "cursor-pointer",
                  isDraggingThis && "opacity-45",
                  selected
                    ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-medium text-[var(--color-fg)]"
                    : "border-transparent text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                )}
              >
                <span aria-hidden className={cn("inline-flex h-[15px] w-[15px] flex-none items-center justify-center [&>svg]:h-full [&>svg]:w-full", selected ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-subtle)]")}>
                  {item.icon}
                </span>
                <span className="flex min-w-0 flex-1 items-center gap-1.5">
                  <span className="truncate text-[13px]">{item.label}</span>
                  {item.tag && (
                    <span className="flex-none rounded-[var(--radius-xs)] border border-[var(--color-line)] bg-[var(--color-surface)] px-1.5 py-[1px] text-[10px] font-medium leading-[1.3] text-[var(--color-fg-subtle)]">
                      {item.tag}
                    </span>
                  )}
                </span>
                {item.off && <span className="flex-none text-[11px] text-[var(--color-fg-faint)]">{t("common.status.off")}</span>}
                {!item.off && item.badge && (
                  <span className="flex-none text-[11px] tabular-nums text-[var(--color-fg-faint)]">{item.badge}</span>
                )}
                {item.status && (
                  <span
                    role="img"
                    aria-label={item.status.label}
                    className={cn("h-2 w-2 flex-none rounded-full", STATUS_DOT[item.status.tone])}
                  />
                )}
              </button>
              {showBottomIndicator && (
                <span
                  aria-hidden
                  className="pointer-events-none absolute inset-x-2 -bottom-[2px] z-10 h-[2px] rounded-full bg-[var(--color-accent)]"
                />
              )}
            </div>
          </Fragment>
        );
      })}
    </div>
  );
}
