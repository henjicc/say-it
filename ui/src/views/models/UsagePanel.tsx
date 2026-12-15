import { useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Tabs } from "@/components/ui/Tabs";
import { isLocalProviderTarget } from "@/components/ui/ProviderIcon";
import { optionsForScene, useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { llmModelPickerOptions, llmModelValue, localPolishModelOptions, unavailableLlmLabel } from "@/features/models/llmModelOptions";
import { isVisionCapableLlm, OnlineScreenNoticeModal, resolveOnlineLlm, type OnlineScreenNoticeRequest } from "@/features/models/OnlineScreenNoticeModal";
import { isManagedProvider, providerReady } from "@/features/models/providerModels";
import { hasLiveInterpretCatalogModels, UsageEditScope, useUsageIssue } from "@/features/models/usage";
import { useT } from "@/i18n";
import type { ExecutionMode } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore, type VoiceAssistantActionKey } from "@/store/useUiStore";
import { LiveInterpretModelRow } from "@/views/assistant/LiveInterpretPanel";
import { AsrModelRow } from "@/views/dictation/DictationSections";
import { OcrModelRow, SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow } from "@/views/subtitles/SubtitleSections";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { SubtitleOptimizeModelRow } from "@/components/transcription/AiOptimizeButton";
import { TranscriptionModelRow } from "@/views/TranscriptionView";
import { AssistantModelRow, useUsageAssistantPrefs } from "@/views/VoiceAssistantPanel";

/** 默认大模型：没单独选模型的功能（含「跟随默认大模型」与自动学习）使用它。 */
function DefaultLlmRow({
  assistantPrefs,
  saveAssistantPrefs,
}: {
  assistantPrefs: ReturnType<typeof useUsageAssistantPrefs>["prefs"];
  saveAssistantPrefs: ReturnType<typeof useUsageAssistantPrefs>["save"];
}) {
  const t = useT();
  const allProfiles = useProviderStore((state) => state.profiles);
  const profiles = allProfiles.filter(
    (profile) => profile.enabled && profile.capabilities.includes("llm"),
  );
  const defaults = useProviderStore((state) => state.defaults);
  const setDefault = useProviderStore((state) => state.setDefault);
  const updateConfig = useProviderStore((state) => state.updateConfig);
  const dictPrefs = useDictPrefs((state) => state.prefs);
  const patchDict = useDictPrefs((state) => state.patch);
  const [error, setError] = useState("");
  const [pending, setPending] = useState<{
    providerId: string;
    model: string;
    notice: OnlineScreenNoticeRequest;
    target: "polish" | "vision" | "assistant-text" | "both";
  } | null>(null);
  const executionMode = useExecutionModeStore((state) => state.mode);
  const current = profiles.find((profile) => profile.id === defaults.llm);
  const selected = current ? llmModelValue(current.id, String(current.config?.model ?? "")) : "";
  const fallbackLabel = current ? unavailableLlmLabel(current.id, String(current.config?.model ?? ""), allProfiles) : undefined;
  const rawIssue = useUsageIssue(current?.id, true, "llm");
  const issue = executionMode === "local"
    ? <span role="status" className="text-[var(--color-fg-subtle)]">{t("models.usage.defaultLlmLocalNotice")}</span>
    : rawIssue;

  const commit = async (providerId: string, model: string): Promise<boolean> => {
    setError("");
    try {
      await updateConfig(providerId, { model });
      if (providerId !== defaults.llm) await setDefault("llm", providerId);
      return true;
    } catch (reason) {
      setError(t("models.common.saveFailed", { reason: String(reason) }));
      return false;
    }
  };

  const change = (value: string) => {
    const [providerId, model] = JSON.parse(value) as [string, string];
    if (value === selected) return;
    const online = resolveOnlineLlm(providerId, model, allProfiles, providerId);
    if (online) {
      const visionCapable = isVisionCapableLlm(online.profile, online.model);
      const affectsVision = assistantPrefs.ask.llmProviderId === "default"
        && assistantPrefs.screenVisionEnabled
        && !assistantPrefs.screenVisionOnlineNoticeDismissed
        && visionCapable;
      const affectsPolish = dictPrefs.smartLlmProviderId === "default"
        && dictPrefs.activeAppContextEnabled
        && !dictPrefs.activeAppContextOnlineNoticeDismissed;
      const affectsAssistantText = assistantPrefs.ask.llmProviderId === "default"
        && !visionCapable
        && dictPrefs.activeAppContextEnabled
        && !dictPrefs.activeAppContextOnlineNoticeDismissed;
      if (affectsVision && affectsPolish) {
        setPending({
          providerId,
          model,
          target: "both",
          notice: { kind: "default-both-switch", modelLabel: online.label },
        });
        return;
      }
      if (affectsVision) {
        setPending({
          providerId,
          model,
          target: "vision",
          notice: { kind: "assistant-vision-switch", modelLabel: online.label },
        });
        return;
      }
      if (affectsPolish) {
        setPending({
          providerId,
          model,
          target: "polish",
          notice: { kind: "polish-switch", modelLabel: online.label },
        });
        return;
      }
      if (affectsAssistantText) {
        setPending({
          providerId,
          model,
          target: "assistant-text",
          notice: { kind: "assistant-text-switch", modelLabel: online.label },
        });
        return;
      }
    }
    void commit(providerId, model);
  };

  return (
    <>
      <Row
        label={t("models.usage.defaultLlmLabel")}
        controlId="usage-general-llm"
        hint={t("models.usage.defaultLlmHint")}
        message={error ? <span role="alert" className="text-[var(--color-err)]">{error}</span> : issue}
      >
        <div className={ROW_CONTROL_W}>
          <ModelPicker
            id="usage-general-llm"
            value={selected}
            options={llmModelPickerOptions(profiles, selected)}
            fallbackLabel={fallbackLabel}
            panelLabel={t("models.usage.selectDefaultLlm")}
            disabled={executionMode === "local"}
            onChange={change}
          />
        </div>
      </Row>
      <OnlineScreenNoticeModal
        request={pending?.notice ?? null}
        onClose={() => setPending(null)}
        onConfirm={(dontRemind) => {
          if (!pending) return;
          const { providerId, model, target } = pending;
          setPending(null);
          void (async () => {
            if (!(await commit(providerId, model))) return;
            if (dontRemind) {
              if (target === "vision" || target === "both") {
                await saveAssistantPrefs({ ...assistantPrefs, screenVisionOnlineNoticeDismissed: true });
              }
              if (target === "polish" || target === "assistant-text" || target === "both") {
                await patchDict({ activeAppContextOnlineNoticeDismissed: true });
              }
            }
          })();
        }}
        onDisableAndSwitch={(dontRemind) => {
          if (!pending) return;
          const { providerId, model, target } = pending;
          setPending(null);
          void (async () => {
            if (!(await commit(providerId, model))) return;
            if (target === "vision" || target === "both") {
              await saveAssistantPrefs({
                ...assistantPrefs,
                screenVisionEnabled: false,
                ...(dontRemind ? { screenVisionOnlineNoticeDismissed: true } : {}),
              });
            }
            if (target === "polish" || target === "assistant-text" || target === "both") {
              await patchDict({
                activeAppContextEnabled: false,
                ...(dontRemind ? { activeAppContextOnlineNoticeDismissed: true } : {}),
              });
            }
          })();
        }}
      />
    </>
  );
}

function ExecutionModeGroup() {
  const t = useT();
  useModelCatalogRevision();
  const mode = useExecutionModeStore((state) => state.mode);
  const switching = useExecutionModeStore((state) => state.switching);
  const switchMode = useExecutionModeStore((state) => state.switchMode);
  const profiles = useProviderStore((state) => state.profiles);
  const openModels = useUiStore((state) => state.openModels);

  const realtimeAsrOptions = optionsForScene("dictationRealtime");
  const hasLocalAsr = realtimeAsrOptions.some((option) => {
    const profile = profiles.find((item) => item.id === option.providerId);
    return isLocalProviderTarget(profile ?? option.providerId) && (!profile || profile.enabled);
  });
  const hasLocalLlm = localPolishModelOptions(profiles).length > 0;
  const hasCloudAsr = realtimeAsrOptions.some((option) => {
    const profile = profiles.find((item) => item.id === option.providerId);
    if (!profile || !profile.enabled || isLocalProviderTarget(profile)) return false;
    return !isManagedProvider(profile) || providerReady(profile, "asr");
  });
  const hasCloudLlm = profiles.some(
    (profile) =>
      profile.enabled
      && !isLocalProviderTarget(profile)
      && profile.capabilities.includes("llm")
      && (!isManagedProvider(profile) || providerReady(profile, "llm")),
  );

  const missingLocal: string[] = [];
  if (mode === "local" && !hasLocalAsr) missingLocal.push(t("models.usage.missingLocalAsr"));
  if (mode === "local" && !hasLocalLlm) missingLocal.push(t("models.usage.missingLocalPolish"));

  const missingCloud: string[] = [];
  if (mode === "cloud" && !hasCloudAsr) missingCloud.push(t("models.usage.missingCloudAsr"));
  if (mode === "cloud" && !hasCloudLlm) missingCloud.push(t("models.usage.missingCloudLlm"));
  const listSep = t("models.common.listSeparator");

  return (
    <Group>
      <Row
        label={t("models.usage.executionMode")}
        hint={t("models.usage.executionModeHint")}
      >
        <Tabs<ExecutionMode>
          variant="view"
          ariaLabel={t("models.usage.executionMode")}
          tabs={[
            { key: "custom", label: t("models.usage.modeCustom") },
            { key: "local", label: t("models.usage.modeLocal") },
            { key: "cloud", label: t("models.usage.modeCloud") },
          ]}
          active={mode}
          onChange={(next) => {
            if (!switching) void switchMode(next);
          }}
        />
      </Row>
      <Reveal open={mode !== "custom"}>
        <div className="flex flex-wrap items-center justify-between gap-2 pb-1 text-xs leading-relaxed text-[var(--color-fg-subtle)]">
          {mode === "local" ? (
            <>
              <span>
                {missingLocal.length > 0
                  ? t("models.usage.localModeMissing", { missing: missingLocal.join(listSep) })
                  : t("models.usage.localModeReady")}
              </span>
              {missingLocal.length > 0 && (
                <Button size="sm" variant="text" onClick={() => openModels("local")}>
                  {t("models.usage.goLocalModels")}
                </Button>
              )}
            </>
          ) : (
            <span>
              {missingCloud.length > 0
                ? t("models.usage.cloudModeMissing", { missing: missingCloud.join(listSep) })
                : t("models.usage.cloudModeReady")}
            </span>
          )}
        </div>
      </Reveal>
    </Group>
  );
}

/**
 * 各功能用哪个模型，只在这里设置；下拉框里只列已填密钥、并在供应商里设为显示的模型。
 * 分「识别」「文本处理」两组，行名写用在什么场景，对模型的要求放进悬停说明。
 * 翻译只有一个，字幕翻译和助手的翻译输入共用；它可以用大模型，所以归在文本处理。
 */
export function UsagePanel({ simple = false }: { simple?: boolean } = {}) {
  const t = useT();
  useModelCatalogRevision();
  const hasLiveInterpret = hasLiveInterpretCatalogModels();
  const assistant = useUsageAssistantPrefs();
  const actionLabels: Record<VoiceAssistantActionKey, string> = {
    translateSpeech: t("models.usage.translation"),
    editSelection: t("models.usage.action.editSelection"),
    ask: t("models.usage.action.ask"),
  };
  const assistantRow = (action: VoiceAssistantActionKey) => (
    <AssistantModelRow action={action} label={actionLabels[action]} prefs={assistant.prefs} save={assistant.save} />
  );
  return (
    <UsageEditScope>
      <InspectorBody>
        <ExecutionModeGroup />
        <Group title={t("models.usage.groupRecognition")}>
          <AsrModelRow label={t("models.usage.voiceInput")} hint={t("models.usage.voiceInputHint")} />
          <SubtitleAsrRow label={t("models.usage.liveSubtitles")} hint={t("models.usage.liveSubtitlesHint")} />
          <TranscriptionModelRow label={t("models.usage.audioTranscription")} />
          {!simple && <OcrModelRow label={t("models.usage.screenOcr")} />}
        </Group>
        <Group title={t("models.usage.groupText")}>
          <DefaultLlmRow assistantPrefs={assistant.prefs} saveAssistantPrefs={assistant.save} />
          <SmartLlmRow label={t("models.usage.dictationPolish")} />
          <SubtitleOptimizeModelRow label={t("models.usage.subtitleOptimize")} />
          {!simple && assistantRow("editSelection")}
          {!simple && assistantRow("ask")}
          <TranslationModelRow label={t("models.usage.translation")} hint={t("models.usage.translationHint")} />
          {!simple && assistant.message && <p role="alert" className="py-3 text-xs text-[var(--color-err)]">{assistant.message}</p>}
        </Group>
        {hasLiveInterpret && (
          <Group title={t("models.usage.groupLiveInterpret")}>
            <LiveInterpretModelRow
              label={t("models.usage.liveInterpretLabel")}
              hint={t("models.usage.liveInterpretHint")}
            />
          </Group>
        )}
      </InspectorBody>
    </UsageEditScope>
  );
}
