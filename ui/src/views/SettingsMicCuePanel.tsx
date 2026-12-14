import { useRef, useState } from "react";
import { Check, Play } from "lucide-react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { notify } from "@/store/useToastStore";
import { useT, type MessageKey } from "@/i18n";
import { cn } from "@/lib/cn";
import { useDictPrefs, type CueKind } from "@/store/useDictPrefs";
import { MicInputLevelRow } from "@/features/audio/MicControls";
import { CUE_DESIGNS, cueLabel, previewCue, type CueSlot } from "@/lib/cues";
import { CMD, cmd } from "@/lib/tauri";
import { MicRow } from "@/views/dictation/DictationSections";

const CUE_NAME_KEY_BY_START: Record<string, MessageKey> = {
  "beep-up": "settings.micCue.cue.classic",
  "beep-double": "settings.micCue.cue.double",
  "drop-up": "settings.micCue.cue.drop",
  "marimba-up": "settings.micCue.cue.marimba",
  "marimba-low-up": "settings.micCue.cue.marimbaLow",
  "bell-high": "settings.micCue.cue.bell",
  "tick-up": "settings.micCue.cue.tick",
  "soft-high": "settings.micCue.cue.soft",
  "arp-up": "settings.micCue.cue.arp",
};

export function localizedCueLabel(kind: CueKind, translate: ReturnType<typeof useT>): string {
  if (kind === "none") return translate("settings.micCue.cue.none");
  if (kind === "custom") return translate("settings.micCue.cue.custom");
  const design = CUE_DESIGNS.find((d) => d.start === kind || d.end === kind);
  if (design) {
    const key = CUE_NAME_KEY_BY_START[design.start];
    if (key) return translate(key);
  }
  return cueLabel(kind);
}

const SLOT_LABEL_KEY: Record<CueSlot, MessageKey> = {
  start: "settings.micCue.slotStart",
  end: "settings.micCue.slotEnd",
};

const MIC_KEEP_ALIVE_OPTIONS: ReadonlyArray<{ value: string; labelKey: MessageKey }> = [
  { value: "0", labelKey: "settings.micCue.keepAliveOff" },
  { value: "60000", labelKey: "settings.micCue.min1" },
  { value: "300000", labelKey: "settings.micCue.min5" },
  { value: "600000", labelKey: "settings.micCue.min10" },
  { value: "1800000", labelKey: "settings.micCue.min30" },
  { value: "3600000", labelKey: "settings.micCue.hour1" },
  { value: "always", labelKey: "settings.micCue.keepAliveAlways" },
];

const HOLD_OPTIONS: ReadonlyArray<{ value: number; labelKey: MessageKey }> = [
  { value: 1, labelKey: "settings.micCue.min1" },
  { value: 5, labelKey: "settings.micCue.min5" },
  { value: 10, labelKey: "settings.micCue.min10" },
  { value: 30, labelKey: "settings.micCue.min30" },
  { value: 60, labelKey: "settings.micCue.hour1" },
  { value: 0, labelKey: "settings.micCue.holdAlways" },
];

/** 音色表里的一格：左边试听，右边选中。 */
function CueCell({
  slot,
  kind,
  name,
  selected,
  onSelect,
  action,
  canPreview = true,
}: {
  slot: CueSlot;
  kind: CueKind;
  name: string;
  selected: boolean;
  onSelect: () => void;
  /** 替换「选择」按钮的文字，如自定义文件的「选择文件…」。 */
  action?: string;
  canPreview?: boolean;
}) {
  const t = useT();
  const slotLabel = t(SLOT_LABEL_KEY[slot]);
  return (
    <div
      className={cn(
        "flex items-center gap-1 rounded-[var(--radius-md)] border p-1",
        selected ? "border-[var(--color-accent)] bg-[var(--accent-soft)]" : "border-transparent",
      )}
    >
      <IconButton
        size="sm"
        label={t("settings.micCue.previewAria", { slot: slotLabel, name })}
        disabled={!canPreview}
        onClick={() => previewCue(kind, slot)}
      >
        <Play size={14} />
      </IconButton>
      <Button
        size="sm"
        aria-pressed={action ? undefined : selected}
        aria-label={action
          ? t("settings.micCue.selectActionAria", { slot: slotLabel, action })
          : t("settings.micCue.selectCueAria", { slot: slotLabel, name })}
        className={cn("flex-1 justify-center", selected && !action && "text-[var(--color-accent-text)]")}
        onClick={onSelect}
      >
        {action ?? (selected ? <Check size={14} /> : t("settings.micCue.select"))}
      </Button>
    </div>
  );
}

/** 音色选择窗：一行一套音色，开始、结束两列各自试听和选中。 */
function CuePicker({
  open,
  onClose,
  start,
  end,
  onSelect,
  onPickFile,
}: {
  open: boolean;
  onClose: () => void;
  start: CueKind;
  end: CueKind;
  onSelect: (slot: CueSlot, kind: CueKind) => void;
  onPickFile: (slot: CueSlot) => void;
}) {
  const t = useT();
  const current = { start, end };
  const rows: { id: string; name: string; start: CueKind; end: CueKind }[] = [
    ...CUE_DESIGNS.map((design) => ({
      id: design.start,
      name: localizedCueLabel(design.start, t),
      start: design.start,
      end: design.end,
    })),
    { id: "none", name: t("settings.micCue.cue.none"), start: "none", end: "none" },
  ];
  const customLabel = t("settings.micCue.cue.custom");
  return (
    <Modal open={open} onClose={onClose} title={t("settings.micCue.pickerTitle")} className="max-w-xl">
      <div className="grid grid-cols-[minmax(0,1fr)_9rem_9rem] items-center gap-x-2 gap-y-1">
        <span />
        <span className="px-1 text-xs text-[var(--color-fg-muted)]">{t("settings.micCue.slotStart")}</span>
        <span className="px-1 text-xs text-[var(--color-fg-muted)]">{t("settings.micCue.slotEnd")}</span>
        {rows.map((row) => (
          <div key={row.id} className="contents">
            <span className="truncate px-2 text-[13px] text-[var(--color-fg)]">{row.name}</span>
            {(["start", "end"] as const).map((slot) =>
              row[slot] === "none" ? (
                <Button
                  key={slot}
                  size="sm"
                  aria-pressed={current[slot] === "none"}
                  className={cn(current[slot] === "none" && "border-[var(--color-accent)] text-[var(--color-accent-text)]")}
                  onClick={() => onSelect(slot, "none")}
                >
                  {current[slot] === "none" ? <Check size={14} /> : t("settings.micCue.mute")}
                </Button>
              ) : (
                <CueCell
                  key={slot}
                  slot={slot}
                  kind={row[slot]}
                  name={row.name}
                  selected={current[slot] === row[slot]}
                  onSelect={() => onSelect(slot, row[slot])}
                />
              ),
            )}
          </div>
        ))}
        <span className="truncate px-2 text-[13px] text-[var(--color-fg)]">{customLabel}</span>
        {(["start", "end"] as const).map((slot) => (
          <CueCell
            key={slot}
            slot={slot}
            kind="custom"
            name={customLabel}
            selected={current[slot] === "custom"}
            canPreview={current[slot] === "custom"}
            action={current[slot] === "custom" ? t("settings.micCue.replaceFile") : t("settings.micCue.chooseFile")}
            onSelect={() => onPickFile(slot)}
          />
        ))}
      </div>
    </Modal>
  );
}

export function SettingsMicCuePanel({ showMicControls = true }: { showMicControls?: boolean } = {}) {
  const t = useT();
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const cueTargetRef = useRef<"start" | "end" | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const [pickerOpen, setPickerOpen] = useState(false);

  const pickCueFile = (which: "start" | "end") => {
    cueTargetRef.current = which;
    if (fileRef.current) {
      fileRef.current.value = "";
      fileRef.current.click();
    }
  };
  const onCueFile = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    const target = cueTargetRef.current;
    if (!file || !target) return;
    if (file.size > 2 * 1024 * 1024) {
      notify(t("settings.micCue.fileTooLarge"), "err");
      cueTargetRef.current = null;
      return;
    }
    const reader = new FileReader();
    reader.onload = async () => {
      const dataUrl = String(reader.result || "");
      const key = target === "start" ? "dictCueStartData" : "dictCueEndData";
      try {
        await cmd(CMD.updateCustomCue, { which: target, dataUrl });
        try {
          localStorage.setItem(key, dataUrl);
        } catch {
          // 后端已落盘，localStorage 镜像写满时不影响配置生效。
        }
        await patch(target === "start" ? { cueStart: "custom" } : { cueEnd: "custom" });
        previewCue("custom", target);
      } catch (error) {
        console.error("自定义提示音保存失败", error);
        notify(t("settings.micCue.saveFailed", { error: String(error) }), "err");
      } finally {
        cueTargetRef.current = null;
      }
    };
    reader.readAsDataURL(file);
  };

  const onCueSelect = (which: CueSlot, value: CueKind) => {
    void patch(which === "start" ? { cueStart: value } : { cueEnd: value });
    previewCue(value, which);
  };

  return (
    <InspectorBody>
      <Group title={t("settings.micCue.micGroup")}>
        {showMicControls && (
          <>
            <MicRow label={t("settings.micCue.inputDevice")} />
            <MicInputLevelRow />
          </>
        )}
        <Row
          label={t("settings.micCue.keepAlive")}
          hint={t("settings.micCue.keepAliveHint")}
          controlId="mic-keep-alive"
          message={
            prefs.micAlwaysOn ? (
              <span className="text-[var(--color-fg-muted)]">
                {t("settings.micCue.alwaysOnNotice")}
              </span>
            ) : undefined
          }
        >
          <Select
            id="mic-keep-alive"
            className="w-40"
            aria-label={t("settings.micCue.keepAlive")}
            value={prefs.micAlwaysOn ? "always" : String(Math.max(0, prefs.keepAliveMs || 0))}
            onChange={(e) => {
              const raw = e.target.value;
              if (raw === "always") {
                void patch({ micAlwaysOn: true });
              } else {
                void patch({ micAlwaysOn: false, keepAliveMs: Math.max(0, Number(raw) || 0) });
              }
            }}
          >
            {MIC_KEEP_ALIVE_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {t(option.labelKey)}
              </option>
            ))}
            {!prefs.micAlwaysOn
              && !MIC_KEEP_ALIVE_OPTIONS.some((option) => option.value === String(Math.max(0, prefs.keepAliveMs || 0))) && (
                <option value={String(Math.max(0, prefs.keepAliveMs || 0))}>
                  {t("settings.micCue.customSeconds", { seconds: Math.round((prefs.keepAliveMs || 0) / 1000) })}
                </option>
              )}
          </Select>
        </Row>
      </Group>

      <Group title={t("settings.micCue.cuesGroup")}>
        <Row label={t("settings.micCue.enableCues")} hint={t("settings.micCue.enableCuesHint")}>
          <Switch checked={prefs.cueEnabled} onChange={(v) => patch({ cueEnabled: v })} label={t("settings.micCue.enableCues")} />
        </Row>
        <Row label={t("settings.micCue.cueSoundLabel")} hint={t("settings.micCue.cueSoundHint")}>
          <span className="text-[13px] text-[var(--color-fg-muted)]">
            {localizedCueLabel(prefs.cueStart, t)} / {localizedCueLabel(prefs.cueEnd, t)}
          </span>
          <Button size="sm" onClick={() => setPickerOpen(true)}>
            {t("settings.micCue.chooseEllipsis")}
          </Button>
        </Row>
        <Row
          label={t("settings.micCue.holdAudio")}
          hint={t("settings.micCue.holdAudioHint")}
        >
          <Switch checked={prefs.cueHoldEnabled} onChange={(v) => patch({ cueHoldEnabled: v })} label={t("settings.micCue.holdAudio")} />
        </Row>
        <Row
          label={t("settings.micCue.holdDuration")}
          hint={t("settings.micCue.holdDurationHint")}
          disabled={!prefs.cueHoldEnabled}
          message={
            prefs.cueHoldEnabled && prefs.cueHoldMinutes === 0 ? (
              <span className="text-[var(--color-fg-muted)]">{t("settings.micCue.holdAlwaysNotice")}</span>
            ) : undefined
          }
        >
          <Select
            className="w-40"
            aria-label={t("settings.micCue.holdDuration")}
            disabled={!prefs.cueHoldEnabled}
            value={String(prefs.cueHoldMinutes)}
            onChange={(e) => patch({ cueHoldMinutes: Number(e.target.value) })}
          >
            {HOLD_OPTIONS.map((o) => (
              <option key={o.value} value={o.value}>
                {t(o.labelKey)}
              </option>
            ))}
          </Select>
        </Row>
      </Group>
      <CuePicker
        open={pickerOpen}
        onClose={() => setPickerOpen(false)}
        start={prefs.cueStart}
        end={prefs.cueEnd}
        onSelect={onCueSelect}
        onPickFile={pickCueFile}
      />
      <input ref={fileRef} type="file" accept="audio/*" className="hidden" onChange={onCueFile} />
    </InspectorBody>
  );
}
