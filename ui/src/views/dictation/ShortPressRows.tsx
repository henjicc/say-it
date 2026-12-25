import { useId } from "react";
import { Reveal, Row, SliderRow } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { setShortPressSettings } from "@/features/dictation/controller";
import { SHORT_PRESS_MS, shortcutSignature, type ShortcutCombo, type ShortcutTriggerMode } from "@/features/dictation/hotkeys";
import { useT } from "@/i18n";
import { isMacOS, isWindows } from "@/lib/platform";
import { useDictationStore } from "@/store/useDictationStore";

type Binding = ShortcutCombo & { triggerMode: ShortcutTriggerMode; enabled?: boolean };

// 同一组合已绑定单击时，优先执行该动作。
export function supportsShortPress(item: Binding, bindings: Binding[]) {
  return (isWindows || isMacOS) && item.enabled !== false && item.triggerMode === "pressHold"
    && (item.keyCode === "MouseX1" || item.keyCode === "MouseX2")
    && !bindings.some((other) => other.enabled !== false && other.triggerMode === "toggle"
      && shortcutSignature(other) === shortcutSignature(item));
}

export function ShortPressRows({ extraId }: { extraId?: string }) {
  const t = useT();
  const id = useId();
  const extra = useDictationStore((s) => s.extraShortcuts.find((item) => item.id === extraId));
  const mainEnabled = useDictationStore((s) => s.shortPressPassthrough);
  const mainMs = useDictationStore((s) => s.shortPressMs);
  if (extraId !== undefined && !extra) return null;
  const enabled = extra ? (extra.shortPressPassthrough ?? false) : mainEnabled;
  const ms = extra ? (extra.shortPressMs ?? SHORT_PRESS_MS.defaultValue) : mainMs;
  return (
    <>
      <Row
        label={t("dictation.sections.shortPressPassthrough")}
        hint={t("dictation.sections.shortPressPassthroughHint")}
        controlId={id}
      >
        <Switch
          id={id}
          checked={enabled}
          onChange={(checked) => void setShortPressSettings({ enabled: checked }, extraId).catch(() => {})}
        />
      </Row>
      <Reveal open={enabled}>
        <SliderRow
          label={t("dictation.sections.shortPressMs")}
          {...SHORT_PRESS_MS}
          value={ms}
          format={(value) => t("developer.format.ms", { value })}
          onChange={(value) => void setShortPressSettings({ ms: value }, extraId).catch(() => {})}
        />
      </Reveal>
    </>
  );
}
