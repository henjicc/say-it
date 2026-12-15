import { useState } from "react";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { useT } from "@/i18n";
import { ModelPicker, type ModelPickerOption } from "@/features/models/ModelPicker";
import { llmModelValue, llmPickerOptionsForMode, localPolishModelOptions, unavailableLlmLabel } from "@/features/models/llmModelOptions";
import { isAcpProvider } from "@/features/models/providerModels";
import { useOfferedTranslationOptions, useUsageIssue } from "@/features/models/usage";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useTranslationStore, type TranslationPrefs } from "@/store/useTranslationStore";

/**
 * 下拉框的取值：大模型沿用 `llmModelValue` 的 JSON 数组和「default」，
 * 专用翻译模型直接用模型 ID（不会以「[」开头，也不会叫 default）。
 */
function choiceValue(prefs: TranslationPrefs): string {
  if (prefs.engine === "dedicated") return prefs.model;
  return prefs.llmProviderId === "default" ? "default" : llmModelValue(prefs.llmProviderId, prefs.llmModel);
}

function prefsFromChoice(value: string): TranslationPrefs {
  if (value === "default") return { engine: "llm", model: "", llmProviderId: "default", llmModel: "" };
  if (value.startsWith("[")) {
    const [llmProviderId, llmModel] = JSON.parse(value) as [string, string];
    return { engine: "llm", model: "", llmProviderId, llmModel };
  }
  return { engine: "dedicated", model: value, llmProviderId: "default", llmModel: "" };
}

/** 共用的翻译模型：一个下拉框里同时列专用翻译模型和大模型，字幕翻译和助手的翻译输入都用它。 */
export function TranslationModelRow({ label, hint }: { label?: string; hint?: string }) {
  const t = useT();
  const resolvedLabel = label ?? t("common.translation.modelLabel");
  const prefs = useTranslationStore((state) => state.prefs);
  const save = useTranslationStore((state) => state.save);
  const allProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const executionMode = useExecutionModeStore((state) => state.mode);
  const profiles = allProfiles.filter((profile) => profile.enabled && profile.capabilities.includes("llm") && !isAcpProvider(profile));
  const [error, setError] = useState("");
  const value = choiceValue(prefs);
  const dedicated = useOfferedTranslationOptions(prefs.engine === "dedicated" ? prefs.model : "");
  const localOptions = localPolishModelOptions(allProfiles);
  const dedicatedOptions = dedicated.map((option) => ({
    ...option,
    providerLabel: option.providerLabel
      ? t("common.translation.dedicatedWithProvider", { provider: option.providerLabel })
      : t("common.translation.dedicated"),
  }));
  const options: ModelPickerOption[] = llmPickerOptionsForMode({
    mode: executionMode,
    onlineProfiles: profiles,
    localOptions,
    selected: value,
    prefixOptions: dedicatedOptions,
    excludeAcp: true,
  });
  const selected = options.find((option) => option.value === value);
  const resolvedLlmProfile = prefs.engine === "llm"
    ? allProfiles.find((p) => p.id === (prefs.llmProviderId === "default" ? defaultLlmId : prefs.llmProviderId))
    : undefined;
  const acpBlocked = Boolean(resolvedLlmProfile && isAcpProvider(resolvedLlmProfile));
  const fallbackLabel = prefs.engine === "llm"
    ? unavailableLlmLabel(prefs.llmProviderId, prefs.llmModel, allProfiles)
    : undefined;
  const usageIssue = useUsageIssue(
    prefs.engine === "dedicated" ? selected?.providerId : prefs.llmProviderId === "default" ? undefined : prefs.llmProviderId,
    Boolean(selected),
    prefs.engine === "dedicated" ? "translation" : "llm",
  );
  const issue = acpBlocked
    ? <span role="alert" className="text-[var(--color-warn)]">{t("common.translation.acpUnsupportedForSubtitles")}</span>
    : usageIssue;
  const message = error ? <span role="alert" className="text-[var(--color-err)]">{error}</span> : issue;
  return (
    <Row label={resolvedLabel} hint={hint} message={message}>
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          aria-label={resolvedLabel}
          value={value}
          options={options}
          fallbackLabel={fallbackLabel}
          panelLabel={t("common.translation.selectModel")}
          onChange={(next) => {
            setError("");
            save(prefsFromChoice(next)).catch((reason) => setError(t("common.error.saveFailed", { error: String(reason) })));
          }}
        />
      </div>
    </Row>
  );
}
