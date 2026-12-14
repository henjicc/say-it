import { useEffect } from "react";
import { useT } from "@/i18n";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Tabs } from "@/components/ui/Tabs";
import { ShortcutRecorder } from "@/features/dictation/ShortcutRecorder";
import { clearSubtitleShortcut, setSubtitleShortcut } from "@/features/subtitles/controller";
import {
  useSubtitleStore,
  buildSubtitleSource,
  parseSubtitleSource,
  type SubtitleMode,
  type SubtitleOutputMode,
} from "@/store/useSubtitleStore";
import { useAudioDevices } from "@/features/audio/devices";
import { useDictPrefs } from "@/store/useDictPrefs";
import { SUBTITLE_ASR_MODEL_OPTIONS } from "@/features/asr/modelOptions";
import { isMacOS, isWindows } from "@/lib/platform";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { useAsrUsageIssue, useOfferedAsrOptions } from "@/features/models/usage";

const systemAudioSupported = isWindows || isMacOS;
const SUBTITLE_SCENES = ["subtitles"];
const systemAudioSupportsDeviceSelection = isWindows;

export function SubtitleShortcutRow() {
  const t = useT();
  const shortcut = useSubtitleStore((s) => s.shortcut);
  return (
    <Row label={t("subtitles.section.shortcut")} hint={t("subtitles.section.shortcutHint")}>
      <div className={ROW_CONTROL_W}>
        <ShortcutRecorder
          value={shortcut}
          ariaLabel={t("subtitles.section.shortcutAria")}
          onChange={setSubtitleShortcut}
          onClear={clearSubtitleShortcut}
        />
      </div>
    </Row>
  );
}

/** 声音来源。麦克风设备与语音输入共用全局偏好，这里只决定用麦克风还是系统音频。 */
export function SubtitleSourceRow() {
  const t = useT();
  const prefs = useSubtitleStore((s) => s.prefs);
  const running = useSubtitleStore((s) => s.running);
  const patch = useSubtitleStore((s) => s.patch);
  const { inputs, outputs } = useAudioDevices();
  const micDeviceId = useDictPrefs((s) => s.prefs.micDeviceId);
  const dictPatch = useDictPrefs((s) => s.patch);
  const parsedSource = parseSubtitleSource(prefs.source);
  useEffect(() => {
    if (!systemAudioSupported && parsedSource.kind === "system") {
      patch({ source: buildSubtitleSource("mic") });
    }
  }, [parsedSource.kind, patch]);
  const value = parsedSource.kind === "mic" ? buildSubtitleSource("mic", micDeviceId || undefined) : prefs.source;
  const onChange = (nextValue: string) => {
    const next = parseSubtitleSource(nextValue);
    if (next.kind === "mic") dictPatch({ micDeviceId: next.deviceName || "" });
    patch({ source: nextValue });
  };

  return (
    <Row label={t("subtitles.section.source")} hint={t("subtitles.section.sourceHint")}>
      <Select
        className={ROW_CONTROL_W}
        aria-label={t("subtitles.section.source")}
        searchable={inputs.length + outputs.length > 5}
        searchPlaceholder={t("subtitles.section.searchDevice")}
        value={value}
        disabled={running}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value={buildSubtitleSource("mic")}>{t("subtitles.section.sourceMicDefault")}</option>
        <option value={buildSubtitleSource("system")} disabled={!systemAudioSupported}>
          {systemAudioSupported
            ? isMacOS
              ? t("subtitles.section.sourceSystemMac")
              : t("subtitles.section.sourceSystemDefault")
            : t("subtitles.section.sourceSystemUnsupported")}
        </option>
        {inputs.length > 0 && <option value="__group_inputs" disabled>{t("subtitles.section.groupInputs")}</option>}
        {inputs.map((device) => (
          <option key={`in:${device.name}`} value={buildSubtitleSource("mic", device.name)}>{device.name}</option>
        ))}
        {systemAudioSupportsDeviceSelection && outputs.length > 0 && <option value="__group_outputs" disabled>{t("subtitles.section.groupOutputs")}</option>}
        {systemAudioSupportsDeviceSelection && outputs.map((device) => (
          <option key={`out:${device.name}`} value={buildSubtitleSource("system", device.name)}>{device.name}</option>
        ))}
      </Select>
    </Row>
  );
}

/** label 是「用途」页里按功能名显示的行名，功能页里用默认名。 */
export function SubtitleAsrRow({ label, hint }: { label?: string; hint?: string } = {}) {
  const t = useT();
  useModelCatalogRevision();
  const prefs = useSubtitleStore((s) => s.prefs);
  const running = useSubtitleStore((s) => s.running);
  const patch = useSubtitleStore((s) => s.patch);
  const options = useOfferedAsrOptions(SUBTITLE_ASR_MODEL_OPTIONS, prefs.asrModel);
  const issue = useAsrUsageIssue(prefs.asrModel, SUBTITLE_SCENES);
  return (
    <Row label={label ?? t("subtitles.section.asrModel")} hint={hint} controlId="subtitle-asr-model" message={issue}>
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="subtitle-asr-model"
          value={prefs.asrModel}
          disabled={running}
          options={options}
          panelLabel={t("subtitles.section.asrPanelLabel")}
          onChange={(value) => patch({ asrModel: value })}
        />
      </div>
    </Row>
  );
}

export function SubtitleModeRow() {
  const t = useT();
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  return (
    <Row label={t("subtitles.section.mode")} hint={t("subtitles.section.modeHint")}>
      <Tabs
        variant="view"
        ariaLabel={t("subtitles.section.modeAria")}
        tabs={[
          { key: "replace", label: t("subtitles.section.modeReplace") },
          { key: "scroll", label: t("subtitles.section.modeScroll") },
        ]}
        active={prefs.mode}
        onChange={(mode) => patch({ mode: mode as SubtitleMode })}
      />
    </Row>
  );
}

export function SubtitleOutputRow() {
  const t = useT();
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  const tabs: Array<{ key: SubtitleOutputMode; label: string }> = isWindows
    ? [
        { key: "desktop", label: t("subtitles.section.outputDesktop") },
        { key: "obs", label: t("subtitles.section.outputObsBrowser") },
        { key: "spout2", label: t("subtitles.section.outputObsSpout2") },
      ]
    : [
        { key: "desktop", label: t("subtitles.section.outputDesktop") },
        { key: "obs", label: t("subtitles.section.outputObs") },
      ];
  const hint = isWindows
    ? t("subtitles.section.outputHintWin")
    : t("subtitles.section.outputHintOther");
  return (
    <Row label={t("subtitles.section.output")} hint={hint}>
      <Tabs<SubtitleOutputMode>
        variant="view"
        ariaLabel={t("subtitles.section.outputAria")}
        tabs={tabs}
        active={prefs.outputMode}
        onChange={(mode) => {
          patch({ outputMode: mode });
        }}
      />
    </Row>
  );
}
