import { useEffect, useRef, useState } from "react";
import { ChevronDown, FileCode, FileText, Music, Upload } from "lucide-react";
import { useT } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { SubtitleTrackIcon } from "@/components/ui/icons";
import { EXPORT_FORMATS, type ExportFormat } from "@/features/transcription/subtitles";
import { cn } from "@/lib/cn";

const MENU_CLOSE_MS = 125;

function formatIcon(format: ExportFormat) {
  const cls = "h-3.5 w-3.5 flex-none";
  switch (format) {
    case "srt":
      return <SubtitleTrackIcon className={cls} strokeWidth={1.7} />;
    case "vtt":
      return <FileCode className={cls} strokeWidth={1.7} aria-hidden />;
    case "txt":
      return <FileText className={cls} strokeWidth={1.7} aria-hidden />;
    case "lrc":
      return <Music className={cls} strokeWidth={1.7} aria-hidden />;
  }
}

export function ExportMenuButton({
  onSelect,
  disabled = false,
  variant = "primary",
  formats = EXPORT_FORMATS.map((item) => item.key),
  placement = "bottom",
}: {
  onSelect: (format: ExportFormat) => void;
  disabled?: boolean;
  variant?: "primary" | "ghost";
  formats?: readonly ExportFormat[];
  placement?: "bottom" | "top";
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [rendered, setRendered] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open) {
      setRendered(true);
      return;
    }
    const timer = window.setTimeout(() => setRendered(false), MENU_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const items = EXPORT_FORMATS.filter((item) => formats.includes(item.key));
  const singleItem = items.length === 1 ? items[0] : null;

  if (singleItem) {
    return (
      <Button
        size="sm"
        variant={variant}
        disabled={disabled}
        onClick={() => onSelect(singleItem.key)}
      >
        <Upload className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
        <span>{t("transcription.export.action")}</span>
      </Button>
    );
  }

  return (
    <div ref={rootRef} className="relative inline-flex">
      <Button
        size="sm"
        variant={variant}
        disabled={disabled}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <Upload className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
        <span>{t("transcription.export.action")}</span>
        <ChevronDown
          className={cn(
            "h-3 w-3 opacity-80 transition-transform duration-[var(--dur-fast)]",
            open && "rotate-180",
          )}
          strokeWidth={1.8}
          aria-hidden
        />
      </Button>
      {rendered && (
        <div
          role="menu"
          data-state={open ? "open" : "closed"}
          onAnimationEnd={() => {
            if (!open) setRendered(false);
          }}
          className={cn(
            "dropdown-menu-panel absolute right-0 z-[var(--z-popover)] w-44 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1 shadow-[var(--shadow-popover)]",
            placement === "top" ? "bottom-[calc(100%+6px)]" : "top-[calc(100%+6px)]",
          )}
        >
          {items.map((item) => {
            const isDefault = item.key === "srt";
            return (
              <button
                key={item.key}
                type="button"
                role="menuitem"
                onClick={() => {
                  setOpen(false);
                  onSelect(item.key);
                }}
                className={cn(
                  "flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs transition-colors",
                  isDefault
                    ? "bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)] hover:bg-[var(--accent-soft-strong)]"
                    : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
                )}
              >
                <span className="flex items-center gap-2">
                  {formatIcon(item.key)}
                  <span>{t(item.labelKey)}</span>
                </span>
                <span className="font-mono text-[11px] opacity-65">.{item.extension}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
