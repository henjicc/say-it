import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/Button";
import { InputAffixButton } from "@/components/ui/InputAffixButton";
import { ClearIcon } from "@/components/ui/icons";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import {
  beginShortcutCapture,
  shortcutLabel,
  type ShortcutCombo,
} from "@/features/dictation/hotkeys";

interface ShortcutRecorderProps {
  value: ShortcutCombo;
  onChange: (shortcut: ShortcutCombo) => void | Promise<void>;
  onClear?: () => void | Promise<void>;
  disabled?: boolean;
  ariaLabel?: string;
}

export function ShortcutRecorder({ value, onChange, onClear, disabled, ariaLabel }: ShortcutRecorderProps) {
  const t = useT();
  const resolvedAriaLabel = ariaLabel ?? t("dictation.shortcutRecorder.defaultAriaLabel");
  const [capturing, setCapturing] = useState(false);
  const [preview, setPreview] = useState("");
  const cancelRef = useRef<(() => void) | null>(null);

  useEffect(() => () => cancelRef.current?.(), []);
  useEffect(() => {
    if (disabled) cancelRef.current?.();
  }, [disabled]);
  useEffect(() => {
    const cancel = () => cancelRef.current?.();
    window.addEventListener("blur", cancel);
    return () => window.removeEventListener("blur", cancel);
  }, []);

  const toggleCapture = () => {
    if (disabled) return;
    if (capturing) {
      cancelRef.current?.();
      return;
    }
    setCapturing(true);
    setPreview("");
    cancelRef.current = beginShortcutCapture(
      async (shortcut) => {
        cancelRef.current = null;
        setCapturing(false);
        setPreview("");
        await onChange(shortcut);
      },
      () => {
        cancelRef.current = null;
        setCapturing(false);
        setPreview("");
      },
      (nextPreview) => setPreview(nextPreview),
    );
  };

  const label = shortcutLabel(value);
  const showAffix = capturing || (Boolean(label) && Boolean(onClear));
  return (
    <div
      className="relative min-w-0"
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) cancelRef.current?.();
      }}
      onKeyDown={(event) => {
        if (disabled || capturing || !label || !onClear || event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
        if (event.key === "Delete" || event.key === "Backspace") {
          event.preventDefault();
          void onClear();
        }
      }}
    >
      <Button
        disabled={disabled}
        aria-label={t("dictation.shortcutRecorder.buttonAria", {
          label: resolvedAriaLabel,
          value: capturing
            ? preview || t("dictation.shortcutRecorder.pressKeysEsc")
            : label || t("dictation.shortcutRecorder.clickToSet"),
        })}
        aria-pressed={capturing}
        data-empty={!capturing && !label ? "" : undefined}
        onClick={() => { if (!capturing) toggleCapture(); }}
        className={cn(
          "ui-value-control w-full justify-start text-left",
          showAffix && "pr-10",
          capturing && "border-[var(--accent-ring)] text-[var(--color-accent-text)]",
          !capturing && !label && "text-[var(--color-fg-subtle)]",
        )}
      >
        <span className="truncate" aria-live="polite">
          {capturing
            ? preview || t("dictation.shortcutRecorder.pressKeys")
            : label || t("dictation.shortcutRecorder.clickToSet")}
        </span>
      </Button>
      {showAffix && (
        <InputAffixButton
          label={capturing
            ? t("dictation.shortcutRecorder.cancelCapture", { label: resolvedAriaLabel })
            : t("dictation.shortcutRecorder.clear", { label: resolvedAriaLabel })}
          title=""
          disabled={disabled}
          onClick={() => {
            if (capturing) toggleCapture();
            else void onClear?.();
          }}
        >
          <ClearIcon />
        </InputAffixButton>
      )}
    </div>
  );
}
