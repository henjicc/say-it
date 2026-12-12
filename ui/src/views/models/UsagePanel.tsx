import { useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Group, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { ModelPicker } from "@/features/models/ModelPicker";
import { llmModelPickerOptions, llmModelValue, unavailableLlmLabel } from "@/features/models/llmModelOptions";
import { isVisionCapableLlm, OnlineScreenNoticeModal, resolveOnlineLlm, type OnlineScreenNoticeRequest } from "@/features/models/OnlineScreenNoticeModal";
import { UsageEditScope, useUsageIssue } from "@/features/models/usage";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useProviderStore } from "@/store/useProviderStore";
import { AsrModelRow } from "@/views/dictation/DictationSections";
import { OcrModelRow, SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow } from "@/views/subtitles/SubtitleSections";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { SubtitleOptimizeModelRow } from "@/components/transcription/AiOptimizeButton";
import { TranscriptionModelRow } from "@/views/TranscriptionView";
import { ACTION_LABELS, AssistantModelRow, useUsageAssistantPrefs } from "@/views/VoiceAssistantPanel";
import type { AssistantActionKey } from "@/store/useUiStore";

/** 默认大模型：没单独选模型的功能（含「跟随默认大模型」与自动学习）使用它。 */
function DefaultLlmRow({
  assistantPrefs,
  saveAssistantPrefs,
}: {
  assistantPrefs: ReturnType<typeof useUsageAssistantPrefs>["prefs"];
  saveAssistantPrefs: ReturnType<typeof useUsageAssistantPrefs>["save"];
}) {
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
  const current = profiles.find((profile) => profile.id === defaults.llm);
  const selected = current ? llmModelValue(current.id, String(current.config?.model ?? "")) : "";
  const fallbackLabel = current ? unavailableLlmLabel(current.id, String(current.config?.model ?? ""), allProfiles) : undefined;
  const issue = useUsageIssue(current?.id, true, "llm");

  const commit = async (providerId: string, model: string): Promise<boolean> => {
    setError("");
    try {
      await updateConfig(providerId, { model });
      if (providerId !== defaults.llm) await setDefault("llm", providerId);
      return true;
    } catch (reason) {
      setError(`保存失败：${String(reason)}`);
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
        label="默认大模型"
        controlId="usage-general-llm"
        hint="没有单独选择模型的功能会使用它，例如选了「跟随默认大模型」的语音输入整理和助手。"
        message={error ? <span role="alert" className="text-[var(--color-err)]">{error}</span> : issue}
      >
        <div className={ROW_CONTROL_W}>
          <ModelPicker
            id="usage-general-llm"
            value={selected}
            options={llmModelPickerOptions(profiles, selected)}
            fallbackLabel={fallbackLabel}
            panelLabel="选择默认大模型"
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

/**
 * 各功能用哪个模型，只在这里设置；下拉框里只列已填密钥、并在供应商里设为显示的模型。
 * 分「识别」「文本处理」两组，行名写用在什么场景，对模型的要求放进悬停说明。
 * 翻译只有一个，字幕翻译和助手的翻译输入共用；它可以用大模型，所以归在文本处理。
 */
export function UsagePanel({ simple = false }: { simple?: boolean } = {}) {
  const assistant = useUsageAssistantPrefs();
  const assistantRow = (action: AssistantActionKey) => (
    <AssistantModelRow action={action} label={ACTION_LABELS[action]} prefs={assistant.prefs} save={assistant.save} />
  );
  return (
    <UsageEditScope>
      <InspectorBody>
        <Group title="识别">
          <AsrModelRow label="语音输入" hint="边说边识别，说完很快出字，准确优先。" />
          <SubtitleAsrRow label="实时字幕" hint="边说边出字，要求速度快。" />
          <TranscriptionModelRow label="录音转写" />
          {!simple && <OcrModelRow label="屏幕文字" />}
        </Group>
        <Group title="文本处理">
          <DefaultLlmRow assistantPrefs={assistant.prefs} saveAssistantPrefs={assistant.save} />
          <SmartLlmRow label="语音输入整理" />
          <SubtitleOptimizeModelRow label="字幕 AI 优化" />
          {!simple && assistantRow("editSelection")}
          {!simple && assistantRow("ask")}
          <TranslationModelRow label="翻译" hint="字幕翻译和助手的翻译输入共用。可以选专用翻译模型，也可以选大模型。" />
          {!simple && assistant.message && <p role="alert" className="py-3 text-xs text-[var(--color-err)]">{assistant.message}</p>}
        </Group>
      </InspectorBody>
    </UsageEditScope>
  );
}
