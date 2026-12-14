import { useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { Textarea } from "@/components/ui/Input";
import { LogPanel } from "@/components/ui/LogPanel";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { getContextDebugShortcutHint, contextDebugShortcutLabel } from "@/lib/platform";
import { useDictationStore } from "@/store/useDictationStore";
import { toggleDictation, clearDictLog } from "@/features/dictation/controller";
import { CMD, cmd } from "@/lib/tauri";
import { useDeveloperStore } from "@/store/useDeveloperStore";

const toneClass: Record<string, string> = {
  "": "text-[var(--color-fg-muted)]",
  ok: "text-[var(--color-ok)]",
  err: "text-[var(--color-err)]",
};

/** 开发者模式：当前软件上下文预览、手动听写与日志。 */
export function DictationDebugSection() {
  const developer = useDeveloperStore((s) => s.enabled);
  if (!developer) return null;
  return <DictationDebugSectionBody />;
}

function DictationDebugSectionBody() {
  const t = useT();
  const { statusText, statusTone, latestText, log, recording } = useDictationStore(
    useShallow((s) => ({
      statusText: s.statusText,
      statusTone: s.statusTone,
      latestText: s.latestText,
      log: s.log,
      recording: s.recording,
    })),
  );
  const [opening, setOpening] = useState(false);
  const [notice, setNotice] = useState("");

  const openContextDebug = async () => {
    setOpening(true);
    setNotice("");
    try {
      await cmd(CMD.openActiveAppContextDebug);
      setNotice(t("settings.debug.windowOpened"));
    } catch (error) {
      setNotice(t("settings.debug.openFailed", { error: String(error) }));
    } finally {
      setOpening(false);
    }
  };

  return (
    <Group title={t("settings.debug.groupTitle")}>
      <Row
        label={t("settings.debug.contextLabel")}
        hint={t("settings.debug.contextHint", { shortcut: contextDebugShortcutLabel, hint: getContextDebugShortcutHint() })}
        message={notice && <span role="status">{notice}</span>}
      >
        <Button size="sm" disabled={opening} onClick={() => void openContextDebug()}>{opening ? t("settings.debug.opening") : t("settings.debug.openWindow")}</Button>
      </Row>
      <Row label={t("settings.debug.manualDictation")} message={<span role="status" className={cn(toneClass[statusTone])}>{statusText}</span>}>
        <Button size="sm" variant={recording ? "danger" : "primary"} onClick={toggleDictation}>{recording ? t("settings.debug.stopAndInsert") : t("settings.debug.startManual")}</Button>
      </Row>
      <div className="flex flex-col gap-2 p-3.5">
        <Textarea rows={3} readOnly aria-label={t("settings.debug.latestAria")} value={latestText} placeholder={t("settings.debug.latestPlaceholder")} />
        <div><Button size="sm" onClick={clearDictLog}>{t("settings.debug.clearLog")}</Button></div>
        <LogPanel>{log}</LogPanel>
      </div>
    </Group>
  );
}
