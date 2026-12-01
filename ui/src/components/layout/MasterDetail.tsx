import { Fragment } from "react";
import { useScrollFade } from "@/hooks/useScrollFade";
import { cn } from "@/lib/cn";
import { WindowDragStrip } from "./WindowDragStrip";

/**
 * 专业模式页面骨架：中间一栏是本页的分类列表，右侧检查器展示
 * 选中条目的设置。两栏各自滚动。检查器内容默认限宽居中；wide 用于字幕编辑器这类需要铺满的内容。
 */
export function MasterDetail({
  title,
  titleRight,
  list,
  listFooter,
  wide = false,
  embedded = false,
  children,
}: {
  title: React.ReactNode;
  titleRight?: React.ReactNode;
  list: React.ReactNode;
  listFooter?: React.ReactNode;
  wide?: boolean;
  embedded?: boolean;
  children: React.ReactNode;
}) {
  const listScrollRef = useScrollFade<HTMLDivElement>();
  const mainScrollRef = useScrollFade<HTMLElement>();
  return (
    <div className="flex min-h-0 flex-1">
      <section className="flex w-[var(--list-col-w)] flex-none flex-col border-r border-[var(--color-line)] bg-[var(--color-bg)]">
        {!embedded && <WindowDragStrip />}
        <div className="flex min-h-0 flex-1 flex-col px-3 pt-5 pb-4">
          <div className="flex h-7 items-center justify-between gap-2 px-2">
            <h1 className="text-[14.5px] font-semibold tracking-tight text-[var(--color-fg)]">{title}</h1>
            {titleRight}
          </div>
          <div ref={listScrollRef} className="scroll-fade mt-3 min-h-0 flex-1 overflow-y-auto">{list}</div>
          {listFooter && <div className="mt-3 flex flex-none gap-2 [&>*]:flex-1">{listFooter}</div>}
        </div>
      </section>
      <div className="flex min-w-0 flex-1 flex-col">
        {!embedded && <WindowDragStrip />}
        <main ref={mainScrollRef} className="scroll-fade min-h-0 flex-1 overflow-y-auto px-10 pt-5 pb-10">
          <div className={cn("w-full", !wide && "mx-auto max-w-[var(--inspector-max-w)]")}>{children}</div>
        </main>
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
  /** 与上一条之间画分隔线，区分不同性质的条目。 */
  dividerBefore?: boolean;
  /** 本条之前的小标题，标出一组同类条目；可带一个操作按钮。 */
  headingBefore?: { label: string; action?: React.ReactNode };
  /** 行尾状态点：已配置为实心点，尚未配置为空心圈。 */
  status?: { tone: "ok" | "unset"; label: string };
}

const STATUS_DOT: Record<NonNullable<NodeItem<string>["status"]>["tone"], string> = {
  ok: "bg-[var(--color-ok)]",
  unset: "border border-[var(--color-fg-faint)]",
};

/** 中栏分类列表：单行、图标 + 名称。条目顺序即使用顺序。 */
export function NodeList<K extends string>({
  items,
  active,
  onSelect,
  ariaLabel,
}: {
  items: NodeItem<K>[];
  active: K;
  onSelect: (key: K) => void;
  ariaLabel: string;
}) {
  return (
    <div role="list" aria-label={ariaLabel} className="flex flex-col gap-0.5">
      {items.map((item) => {
        const selected = item.key === active;
        return (
          <Fragment key={item.key}>
            {item.dividerBefore && <span aria-hidden className="mx-2 my-1.5 h-px bg-[var(--color-line)]" />}
            {item.headingBefore && (
              <div role="listitem" className="mt-3 flex h-6 items-center justify-between px-2.5 text-xs text-[var(--color-fg-faint)]">
                <span>{item.headingBefore.label}</span>
                {item.headingBefore.action}
              </div>
            )}
            <button
              type="button"
              role="listitem"
              aria-current={selected ? "true" : undefined}
              onClick={() => onSelect(item.key)}
              className={cn(
                "flex h-[34px] w-full cursor-pointer items-center gap-2.5 rounded-[var(--radius-sm)] border px-2.5 text-left transition-colors duration-[var(--dur-fast)]",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected
                  ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-medium text-[var(--color-fg)]"
                  : "border-transparent text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
              )}
            >
              <span aria-hidden className={cn("h-[15px] w-[15px] flex-none [&>svg]:h-full [&>svg]:w-full", selected ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-subtle)]")}>
                {item.icon}
              </span>
              <span className="min-w-0 flex-1 truncate text-[13px]">{item.label}</span>
              {item.off && <span className="flex-none text-[11px] text-[var(--color-fg-faint)]">已关闭</span>}
              {item.status && (
                <span
                  role="img"
                  aria-label={item.status.label}
                  className={cn("h-2 w-2 flex-none rounded-full", STATUS_DOT[item.status.tone])}
                />
              )}
            </button>
          </Fragment>
        );
      })}
    </div>
  );
}
