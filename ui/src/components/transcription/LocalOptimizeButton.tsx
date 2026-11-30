import { useEffect, useRef, useState } from "react";
import { ChevronDown, Eraser, Replace, Settings2, SlidersHorizontal, Space, Wand2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Tooltip } from "@/components/ui/Tooltip";
import { applyLocalOptimizeToCurrentSubtitles } from "@/features/transcription/controller";
import {
  SUBTITLE_LOCAL_PRESETS,
  countEnabledCustomFindRules,
  type SubtitleLocalPresetId,
} from "@/features/transcription/localOptimize";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";
import { LocalRulesModal } from "@/views/LocalRulesPanel";

const MENU_CLOSE_MS = 125;

function presetIcon(id: SubtitleLocalPresetId) {
  const cls = "h-3.5 w-3.5 flex-none text-[var(--color-fg-subtle)]";
  switch (id) {
    case "fillers":
      return <Eraser className={cls} strokeWidth={1.75} aria-hidden />;
    case "stutter":
      return <SlidersHorizontal className={cls} strokeWidth={1.75} aria-hidden />;
    case "punctuation":
      return <Space className={cls} strokeWidth={1.75} aria-hidden />;
    case "custom-find":
      return <Replace className={cls} strokeWidth={1.75} aria-hidden />;
  }
}

/** 字幕编辑器工具栏用的「本地优化」轻分裂按钮：左键立即跑已启用本地规则，右键展开快捷预设与规则管理。 */
export function LocalOptimizeButton({ disabled = false }: { disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const [rendered, setRendered] = useState(false);
  const [rulesModalOpen, setRulesModalOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  const cues = useTranscriptionStore((state) => state.editorCues);
  const aiOptimizing = useTranscriptionStore((state) => state.aiOptimizing);
  const localRules = useDictPrefs((state) => state.prefs.localRules);

  const hasCues = Boolean(cues && cues.length > 0);
  const buttonDisabled = disabled || aiOptimizing || !hasCues;
  const enabledCount = localRules.filter((rule) => rule.enabled).length;
  const customFindCount = countEnabledCustomFindRules(localRules);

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

  const undoKey = isMacOS ? "⌘Z" : "Ctrl+Z";
  const tooltipText = !hasCues
    ? "暂无可优化的字幕。"
    : enabledCount > 0
      ? `按当前已启用的 ${enabledCount} 条本地规则即时清理字幕，零费用且保留时间戳（${undoKey} 可撤销）。`
      : "当前未启用任何本地规则，点击右侧下拉可使用快捷预设或管理本地规则。";

  return (
    <>
      <div ref={rootRef} className="relative inline-flex items-center">
        <Tooltip content={tooltipText}>
          <Button
            size="sm"
            variant="text"
            disabled={buttonDisabled}
            onClick={() => {
              if (enabledCount === 0) {
                setOpen(true);
                return;
              }
              applyLocalOptimizeToCurrentSubtitles();
            }}
            className="pr-1.5"
          >
            <Wand2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            <span>本地优化</span>
          </Button>
        </Tooltip>

        <Button
          size="sm"
          variant="text"
          disabled={buttonDisabled}
          aria-label="选择本地优化预设"
          aria-haspopup="menu"
          aria-expanded={open}
          title="快捷预设与本地规则管理"
          onClick={() => setOpen((value) => !value)}
          className="w-6 px-0 text-[var(--color-fg-subtle)]"
        >
          <ChevronDown
            className={cn(
              "h-3 w-3 transition-transform duration-[var(--dur-fast)]",
              open && "rotate-180",
            )}
            strokeWidth={1.8}
            aria-hidden
          />
        </Button>

        {rendered && (
          <div
            role="menu"
            aria-label="本地优化快捷预设"
            data-state={open ? "open" : "closed"}
            onAnimationEnd={() => {
              if (!open) setRendered(false);
            }}
            className="dropdown-menu-panel absolute top-[calc(100%+6px)] right-0 z-[var(--z-popover)] w-56 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1 shadow-[var(--shadow-popover)]"
          >
            <div className="px-2.5 pt-1 pb-1 text-[11px] font-medium text-[var(--color-fg-subtle)]">
              快捷预设
            </div>
            {SUBTITLE_LOCAL_PRESETS.map((preset) => {
              const isCustomEmpty = preset.id === "custom-find" && customFindCount === 0;
              return (
                <Tooltip key={preset.id} content={preset.description}>
                  <button
                    type="button"
                    role="menuitem"
                    disabled={isCustomEmpty}
                    onClick={() => {
                      setOpen(false);
                      applyLocalOptimizeToCurrentSubtitles(preset.id);
                    }}
                    className={cn(
                      "flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs transition-colors",
                      isCustomEmpty
                        ? "cursor-not-allowed text-[var(--color-fg-faint)] opacity-60"
                        : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      {presetIcon(preset.id)}
                      <span className="truncate">{preset.label}</span>
                    </span>
                    {preset.id === "custom-find" && (
                      <span className="shrink-0 font-mono text-[11px] text-[var(--color-fg-subtle)]">
                        {customFindCount} 条
                      </span>
                    )}
                  </button>
                </Tooltip>
              );
            })}

            <div className="my-1 border-t border-[var(--color-line)]" />

            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                setRulesModalOpen(true);
              }}
              className="flex w-full cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs text-[var(--color-fg-muted)] transition-colors hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
            >
              <Settings2 className="h-3.5 w-3.5 flex-none" strokeWidth={1.75} aria-hidden />
              <span>管理本地规则…</span>
            </button>
          </div>
        )}
      </div>

      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
    </>
  );
}
