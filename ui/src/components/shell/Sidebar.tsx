import { useUiStore } from "@/store/useUiStore";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useDeveloperStore } from "@/store/useDeveloperStore";
import { useAvailableUpdates } from "@/store/useUpdaterStore";
import { WindowDragStrip } from "@/components/layout/WindowDragStrip";
import { PRO_BOTTOM_NAV, proNavGroups, type NavItem } from "./navConfig";

function RailButton({
  item,
  active,
  hasDot = false,
  onClick,
}: {
  item: NavItem;
  active: boolean;
  hasDot?: boolean;
  onClick: () => void;
}) {
  const t = useT();
  const label = item.label;
  return (
    <button
      type="button"
      aria-current={active ? "page" : undefined}
      title={hasDot ? t("common.nav.hasUpdateTitle", { label }) : undefined}
      onClick={onClick}
      className={cn(
        "relative flex h-[46px] w-[48px] cursor-pointer flex-col items-center justify-center gap-0.5 rounded-[var(--radius-sm)] border text-[11px] transition-colors duration-[var(--dur-fast)]",
        "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
        active
          ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)] font-semibold text-[var(--color-accent-text)]"
          : "border-transparent text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
      )}
    >
      <span className="h-[17px] w-[17px]">{item.icon}</span>
      {label}
      {hasDot && (
        <span
          aria-hidden
          className="absolute top-1.5 right-2 h-1.5 w-1.5 rounded-full bg-[var(--color-accent)] ring-2 ring-[var(--color-bg-sidebar)]"
        />
      )}
    </button>
  );
}

/** 专业模式左侧图标导航。 */
export function Sidebar() {
  const t = useT();
  const view = useUiStore((s) => s.view);
  const setView = useUiStore((s) => s.setView);
  const developer = useDeveloperStore((s) => s.enabled);
  const { appUpdate, modelUpdates, pluginUpdates } = useAvailableUpdates();
  const hasDotFor = (itemView: NavItem["view"]) =>
    (itemView === "models" && (modelUpdates.length > 0 || pluginUpdates.length > 0))
    || (itemView === "settings" && Boolean(appUpdate));

  return (
    <nav aria-label={t("common.nav.mainAria")} className="flex w-[var(--rail-w)] flex-none flex-col items-center gap-1 border-r border-[var(--color-line)] bg-[var(--color-bg-sidebar)] pt-2.5 pb-3">
      <WindowDragStrip />
      {proNavGroups(developer).map((group, index) => (
        <div key={index} className="flex flex-col items-center gap-1">
          {index > 0 && <span aria-hidden className="my-1.5 h-px w-6 bg-[var(--color-line)]" />}
          {group.map((item) => (
            <RailButton
              key={item.view}
              item={item}
              active={view === item.view}
              hasDot={hasDotFor(item.view)}
              onClick={() => setView(item.view)}
            />
          ))}
        </div>
      ))}
      <div className="flex-1" />
      {PRO_BOTTOM_NAV.map((item) => (
        <RailButton
          key={item.view}
          item={item}
          active={view === item.view}
          hasDot={hasDotFor(item.view)}
          onClick={() => setView(item.view)}
        />
      ))}
    </nav>
  );
}
