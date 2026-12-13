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
import { UsageEditScope, useUsageIssue } from "@/features/models/usage";
import type { ExecutionMode } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore, type AssistantActionKey } from "@/store/useUiStore";
import { AsrModelRow } from "@/views/dictation/DictationSections";
import { OcrModelRow, SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow } from "@/views/subtitles/SubtitleSections";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { SubtitleOptimizeModelRow } from "@/components/transcription/AiOptimizeButton";
import { TranscriptionModelRow } from "@/views/TranscriptionView";
import { ACTION_LABELS, AssistantModelRow, useUsageAssistantPrefs } from "@/views/VoiceAssistantPanel";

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
  const executionMode = useExecutionModeStore((state) => state.mode);
  const current = profiles.find((profile) => profile.id === defaults.llm);
  const selected = current ? llmModelValue(current.id, String(current.config?.model ?? "")) : "";
  const fallbackLabel = current ? unavailableLlmLabel(current.id, String(current.config?.model ?? ""), allProfiles) : undefined;
  const rawIssue = useUsageIssue(current?.id, true, "llm");
  const issue = executionMode === "local"
    ? <span role="status" className="text-[var(--color-fg-subtle)]">纯本地模式下不会使用在线默认大模型。</span>
    : rawIssue;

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
  if (mode === "local" && !hasLocalAsr) missingLocal.push("本地语音识别");
  if (mode === "local" && !hasLocalLlm) missingLocal.push("本地润色模型");

  const missingCloud: string[] = [];
  if (mode === "cloud" && !hasCloudAsr) missingCloud.push("云端识别");
  if (mode === "cloud" && !hasCloudLlm) missingCloud.push("云端大模型");

  return (
    <Group>
      <Row
        label="运行模式"
        hint="一键统一全部能力的模型来源；分别记住自定义、纯本地、纯云端的模型组合，切回自定义自动还原原搭配。"
      >
        <Tabs<ExecutionMode>
          variant="view"
          ariaLabel="运行模式"
          tabs={[
            { key: "custom", label: "自定义" },
            { key: "local", label: "纯本地" },
            { key: "cloud", label: "纯云端" },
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
                  ? `纯本地已生效（数据不上传云端），但尚未安装${missingLocal.join("、")}，对应能力已暂停且不会回落在线。`
                  : "纯本地已生效：识别、润色、翻译、OCR 与热词均不上传云端，不会静默回落在线。"}
              </span>
              {missingLocal.length > 0 && (
                <Button size="sm" variant="text" onClick={() => openModels("local")}>
                  前往本地模型
                </Button>
              )}
            </>
          ) : (
            <span>
              {missingCloud.length > 0
                ? `纯云端已生效，但尚未配置可用的${missingCloud.join("、")}密钥，请在左侧「模型来源」填写。`
                : "纯云端已生效：全部能力统一使用云端模型；切回「自定义」自动还原原搭配。"}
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
  const assistant = useUsageAssistantPrefs();
  const assistantRow = (action: AssistantActionKey) => (
    <AssistantModelRow action={action} label={ACTION_LABELS[action]} prefs={assistant.prefs} save={assistant.save} />
  );
  return (
    <UsageEditScope>
      <InspectorBody>
        <ExecutionModeGroup />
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
