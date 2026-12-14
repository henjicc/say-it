import { HelpLabel } from "@/components/ui/Tooltip";
import { useMemo, useState } from "react";
import { notify, notifyError } from "@/store/useToastStore";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { NumberInput, Textarea } from "@/components/ui/Input";
import { useConfirm } from "@/components/ui/useConfirm";
import { Switch } from "@/components/ui/Switch";
import { useT } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import { saveAppSettings, useAppSettings } from "@/store/useAppSettingsStore";
import { McpIntegrationSection } from "@/views/McpIntegrationSection";

interface HistoryPrefs {
  enabled: boolean;
  finalDraftObservationEnabled: boolean;
  correctionLearningEnabled: boolean;
  cloudLearningContextEnabled: boolean;
  learningMemoryRetentionDays: number;
  retentionDays: number;
  excludedApps: string[];
  smartInputRecordingEnabled: boolean;
  saveAudioEnabled: boolean;
}

function normalize(value: Record<string, unknown>): HistoryPrefs {
  return {
    enabled: value.enabled !== false,
    finalDraftObservationEnabled: value.finalDraftObservationEnabled === true || value.finalDraftLearningEnabled === true,
    correctionLearningEnabled: value.correctionLearningEnabled === true || value.finalDraftLearningEnabled === true,
    cloudLearningContextEnabled: value.cloudLearningContextEnabled === true,
    learningMemoryRetentionDays: Math.min(3650, Math.max(1, Number(value.learningMemoryRetentionDays) || 180)),
    retentionDays: Math.min(3650, Math.max(1, Number(value.retentionDays) || 30)),
    excludedApps: Array.isArray(value.excludedApps) ? value.excludedApps.filter((item): item is string => typeof item === "string") : [],
    smartInputRecordingEnabled: value.smartInputRecordingEnabled === true,
    saveAudioEnabled: value.saveAudioEnabled === true,
  };
}

/** 历史偏好：启动时载入的那一份；设置页与简单模式共用。 */
export function useHistoryPrefs() {
  const raw = useAppSettings((state) => state.settings?.historyPrefs);
  const prefs = useMemo(() => normalize(raw ?? {}), [raw]);

  async function save(next: HistoryPrefs) {
    try {
      await saveAppSettings("history", next as unknown as Record<string, unknown>);
    } catch (error) {
      notifyError(error);
    }
  }

  return { prefs, save };
}

export function SettingsHistoryPanel() {
  const t = useT();
  const { confirm, dialog } = useConfirm();
  const { prefs, save } = useHistoryPrefs();
  const [excludedText, setExcludedText] = useState(() => prefs.excludedApps.join("\n"));

  async function clear() {
    if (
      !(await confirm({
        title: t("settings.history.clearAllTitle"),
        message: t("settings.history.clearAllMessage"),
        confirmLabel: t("settings.history.clearAllConfirm"),
      }))
    ) {
      return;
    }
    try {
      await cmd(CMD.clearHistory);
      notify(t("settings.history.clearedAllToast"));
    } catch (error) {
      notifyError(error);
    }
  }

  async function clearUsage() {
    if (
      !(await confirm({
        title: t("settings.history.clearUsageTitle"),
        message: t("settings.history.clearUsageMessage"),
        confirmLabel: t("settings.history.clearUsageConfirm"),
      }))
    ) {
      return;
    }
    try {
      await cmd(CMD.clearUsageSummary);
      notify(t("settings.history.clearedUsageToast"));
    } catch (error) {
      notifyError(error);
    }
  }

  async function clearLearning() {
    if (
      !(await confirm({
        title: t("settings.history.clearLearningTitle"),
        message: t("settings.history.clearLearningMessage"),
        confirmLabel: t("settings.history.clearLearningConfirm"),
      }))
    ) {
      return;
    }
    try {
      await cmd(CMD.clearLearningMemory);
      notify(t("settings.history.clearedLearningToast"));
    } catch (error) {
      notifyError(error);
    }
  }

  async function setCloudLearningContext(enabled: boolean) {
    if (
      enabled &&
      !(await confirm({
        title: t("settings.history.cloudConfirmTitle"),
        message: t("settings.history.cloudConfirmMessage"),
        confirmLabel: t("settings.history.cloudConfirmAction"),
        danger: false,
      }))
    ) {
      return;
    }
    void save({ ...prefs, cloudLearningContextEnabled: enabled });
  }

  return (
    <InspectorBody>
      <Group title={t("settings.history.localGroup")} description={t("settings.history.localDesc")}>
        <Row label={t("settings.history.saveHistory")} controlId="history-enabled" hint={t("settings.history.saveHistoryHint")}>
          <Switch id="history-enabled" checked={prefs.enabled} onChange={(enabled) => void save({ ...prefs, enabled })} label={t("settings.history.saveHistory")} />
        </Row>
        <Row label={t("settings.history.saveAudio")} controlId="history-save-audio" hint={t("settings.history.saveAudioHint")}>
          <Switch
            id="history-save-audio"
            checked={prefs.saveAudioEnabled}
            disabled={!prefs.enabled}
            onChange={(saveAudioEnabled) => void save({ ...prefs, saveAudioEnabled })}
            label={t("settings.history.saveAudio")}
          />
        </Row>
        <Row label={t("settings.history.saveSmartInput")} controlId="history-smart-input" hint={t("settings.history.saveSmartInputHint")}>
          <Switch
            id="history-smart-input"
            checked={prefs.smartInputRecordingEnabled}
            disabled={!prefs.enabled}
            onChange={(smartInputRecordingEnabled) => void save({ ...prefs, smartInputRecordingEnabled })}
            label={t("settings.history.saveSmartInput")}
          />
        </Row>
        <Row label={t("settings.history.retentionDays")} hint={t("settings.history.retentionDaysHint")}>
          <NumberInput className="w-32" value={prefs.retentionDays} min={1} max={3650} onValueChange={(retentionDays) => void save({ ...prefs, retentionDays })} aria-label={t("settings.history.retentionDaysAria")} />
        </Row>
        <div className="flex flex-col gap-2 p-3.5">
          <span className="text-[13px] text-[var(--color-fg)]"><HelpLabel content={t("settings.history.excludedAppsHint")}>{t("settings.history.excludedApps")}</HelpLabel></span>
          <Textarea value={excludedText} onChange={(event) => setExcludedText(event.target.value)} onBlur={() => {
            const excludedApps = excludedText.split(/\r?\n/).map((item) => item.trim()).filter(Boolean);
            void save({ ...prefs, excludedApps });
          }} placeholder={t("settings.history.excludedAppsPlaceholder")} aria-label={t("settings.history.excludedAppsAria")} />
        </div>
      </Group>

      <Group title={t("settings.history.learningGroup")}>
        <Row label={t("settings.history.observeEdits")} controlId="history-final-draft-observation" hint={t("settings.history.observeEditsHint")}>
          <Switch
            id="history-final-draft-observation"
            checked={prefs.finalDraftObservationEnabled}
            disabled={!prefs.enabled}
            onChange={(finalDraftObservationEnabled) => void save({
              ...prefs,
              finalDraftObservationEnabled,
              correctionLearningEnabled: finalDraftObservationEnabled ? prefs.correctionLearningEnabled : false,
              cloudLearningContextEnabled: finalDraftObservationEnabled ? prefs.cloudLearningContextEnabled : false,
            })}
            label={t("settings.history.observeEdits")}
          />
        </Row>
        <Row label={t("settings.history.correctionLearning")} controlId="history-correction-learning" hint={t("settings.history.correctionLearningHint")}>
          <Switch
            id="history-correction-learning"
            checked={prefs.correctionLearningEnabled}
            disabled={!prefs.enabled || !prefs.finalDraftObservationEnabled}
            onChange={(correctionLearningEnabled) => void save({
              ...prefs,
              correctionLearningEnabled,
              cloudLearningContextEnabled: correctionLearningEnabled ? prefs.cloudLearningContextEnabled : false,
            })}
            label={t("settings.history.correctionLearning")}
          />
        </Row>
        <Row label={t("settings.history.cloudLearning")} controlId="history-cloud-learning" hint={t("settings.history.cloudLearningHint")}>
          <Switch
            id="history-cloud-learning"
            checked={prefs.cloudLearningContextEnabled}
            disabled={!prefs.correctionLearningEnabled}
            onChange={(enabled) => void setCloudLearningContext(enabled)}
            label={t("settings.history.cloudLearning")}
          />
        </Row>
        <Row label={t("settings.history.learningRetentionDays")} hint={t("settings.history.learningRetentionDaysHint")}>
          <NumberInput className="w-32" value={prefs.learningMemoryRetentionDays} min={1} max={3650} onValueChange={(learningMemoryRetentionDays) => void save({ ...prefs, learningMemoryRetentionDays })} aria-label={t("settings.history.learningRetentionDays")} />
        </Row>
      </Group>

      <McpIntegrationSection />

      <Group title={t("settings.history.cleanupGroup")}>
        <Row label={t("settings.history.cleanupAllLabel")} message={t("settings.history.cleanupAllMessage")}>
          <Button size="sm" variant="danger" onClick={() => void clear()}>{t("settings.history.cleanupAllButton")}</Button>
        </Row>
        <Row label={t("settings.history.cleanupUsageLabel")} hint={t("settings.history.cleanupUsageHint")}>
          <Button size="sm" variant="danger" onClick={() => void clearUsage()}>{t("settings.history.cleanupUsageButton")}</Button>
        </Row>
        <Row label={t("settings.history.cleanupLearningLabel")} hint={t("settings.history.cleanupLearningHint")}>
          <Button size="sm" variant="danger" onClick={() => void clearLearning()}>{t("settings.history.cleanupLearningButton")}</Button>
        </Row>
      </Group>
      {dialog}
    </InspectorBody>
  );
}
