import { useState } from "react";
import { useI18n, useT } from "@/i18n";
import { localizeModelLabel } from "@/i18n/catalog";
import { Button } from "@/components/ui/Button";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { Switch } from "@/components/ui/Switch";
import { Modal } from "@/components/ui/Modal";
import { ocrOptionsForScene, useModelCatalogRevision, type OcrModelOption } from "@/features/asr/modelRegistry";
import { ModelPicker, type ModelPickerOption } from "@/features/models/ModelPicker";
import { LOCAL_POLISH_TEMPLATES } from "@/features/onboarding/setup";
import { llmModelValue, llmPickerOptionsForMode, localPolishModelOptions, unavailableLlmLabel } from "@/features/models/llmModelOptions";
import { OnlineScreenNoticeModal, resolveOnlineLlm, type OnlineScreenNoticeRequest } from "@/features/models/OnlineScreenNoticeModal";
import { isManagedProvider, providerReady } from "@/features/models/providerModels";
import { useUsageIssue } from "@/features/models/usage";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore } from "@/store/useUiStore";
import { AutoIntentConfigModal } from "@/views/smart-text/AutoIntentConfigModal";

/** 听写智能处理用的大模型。label 是「用途」页里按功能名显示的行名。 */
export function SmartLlmRow({ label }: { label?: string } = {}) {
  const t = useT();
  const resolvedLabel = label ?? t("dictation.modelRows.smartModel");
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const allProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const executionMode = useExecutionModeStore((state) => state.mode);
  const profiles = allProfiles.filter((profile) => profile.enabled && profile.capabilities.includes("llm"));
  const localOptions = localPolishModelOptions(allProfiles);
  const selected = prefs.smartLlmProviderId === "default" ? "default" : llmModelValue(prefs.smartLlmProviderId, prefs.smartLlmModel);
  const options: ModelPickerOption[] = llmPickerOptionsForMode({
    mode: executionMode,
    onlineProfiles: profiles,
    localOptions,
    selected,
  });
  const local = localOptions.some((option) => option.value === selected);
  const usageIssue = useUsageIssue(prefs.smartLlmProviderId === "default" ? undefined : prefs.smartLlmProviderId, true, "llm");
  const issue = local && !LOCAL_POLISH_TEMPLATES.includes(prefs.smartTemplateId)
    ? <span role="status" className="text-[var(--color-err)]">{t("dictation.modelRows.localTemplateOnly")}</span>
    : usageIssue;
  const fallbackLabel = unavailableLlmLabel(prefs.smartLlmProviderId, prefs.smartLlmModel, allProfiles);
  const [pendingSwitch, setPendingSwitch] = useState<{
    providerId: string;
    model: string;
    notice: OnlineScreenNoticeRequest;
  } | null>(null);

  const handleModelChange = (value: string) => {
    const next = value === "default"
      ? { providerId: "default", model: "" }
      : (() => {
          const [providerId, model] = JSON.parse(value) as [string, string];
          return { providerId, model };
        })();
    if (next.providerId === prefs.smartLlmProviderId && next.model === prefs.smartLlmModel) return;
    if (prefs.activeAppContextEnabled && !prefs.activeAppContextOnlineNoticeDismissed) {
      const online = resolveOnlineLlm(next.providerId, next.model, allProfiles, defaultLlmId);
      if (online) {
        setPendingSwitch({
          ...next,
          notice: { kind: "polish-switch", modelLabel: online.label },
        });
        return;
      }
    }
    void patch({ smartLlmProviderId: next.providerId, smartLlmModel: next.model });
  };

  return (
    <>
      <Row label={resolvedLabel} controlId="smart-text-llm-model" message={issue}>
        <div className={ROW_CONTROL_W}>
          <ModelPicker
            id="smart-text-llm-model"
            value={selected}
            options={options}
            fallbackLabel={fallbackLabel}
            panelLabel={t("dictation.modelRows.pickSmartModel")}
            onChange={handleModelChange}
          />
        </div>
      </Row>
      <OnlineScreenNoticeModal
        request={pendingSwitch?.notice ?? null}
        onClose={() => setPendingSwitch(null)}
        onConfirm={(dontRemind) => {
          if (!pendingSwitch) return;
          const { providerId, model } = pendingSwitch;
          setPendingSwitch(null);
          void patch({
            smartLlmProviderId: providerId,
            smartLlmModel: model,
            ...(dontRemind ? { activeAppContextOnlineNoticeDismissed: true } : {}),
          });
        }}
        onDisableAndSwitch={(dontRemind) => {
          if (!pendingSwitch) return;
          const { providerId, model } = pendingSwitch;
          setPendingSwitch(null);
          void patch({
            smartLlmProviderId: providerId,
            smartLlmModel: model,
            activeAppContextEnabled: false,
            ...(dontRemind ? { activeAppContextOnlineNoticeDismissed: true } : {}),
          });
        }}
      />
    </>
  );
}

/**
 * 按键听写的自动识别意图开关（供语音输入页使用）。
 * 支持本地 SayIt-Polish（内置润色模板）与已配置的在线大模型（全部模板）；未满足时置灰展示原因并提供跳转入口。
 */
export function AutoIntentRow({
  onOpenPolish,
  simple = false,
}: {
  onOpenPolish?: () => void;
  simple?: boolean;
} = {}) {
  const t = useT();
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const [configOpen, setConfigOpen] = useState(false);
  const profiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const executionMode = useExecutionModeStore((state) => state.mode);
  const effectiveProviderId = prefs.smartLlmProviderId === "default"
    ? defaultLlmId
    : prefs.smartLlmProviderId;
  const selectedProfile = profiles.find((profile) => profile.id === effectiveProviderId);
  const isLocalPolish = Boolean(
    selectedProfile?.enabled && selectedProfile.capabilities.includes("polish"),
  );
  const hasOnlineModel = Boolean(
    prefs.smartLlmModel.trim() || String(selectedProfile?.config?.model ?? "").trim(),
  );
  const isOnlineLlm = Boolean(
    executionMode !== "local"
    && selectedProfile?.enabled
    && selectedProfile.capabilities.includes("llm")
    && hasOnlineModel
    && (!isManagedProvider(selectedProfile) || providerReady(selectedProfile, "llm")),
  );
  const templateOk = !isLocalPolish || LOCAL_POLISH_TEMPLATES.includes(prefs.smartTemplateId);
  const modelOk = isLocalPolish || isOnlineLlm;
  const available = prefs.smartProcessingEnabled && modelOk && templateOk;
  const openPolish = onOpenPolish ?? (() => useUiStore.getState().setDictationNode("smart"));

  let unavailableHint: { text: string; action: string } | null = null;
  if (!prefs.smartProcessingEnabled) {
    unavailableHint = { text: t("dictation.modelRows.needPolishText"), action: t("dictation.modelRows.needPolishAction") };
  } else if (!modelOk) {
    unavailableHint = { text: t("dictation.modelRows.needModelText"), action: t("dictation.modelRows.needModelAction") };
  } else if (!templateOk) {
    unavailableHint = { text: t("dictation.modelRows.needTemplateText"), action: t("dictation.modelRows.needTemplateAction") };
  }

  return (
    <>
      <Row
        label={t("dictation.modelRows.autoIntent")}
        controlId="smart-text-auto-intent"
        hint={t("dictation.modelRows.autoIntentHint")}
        message={unavailableHint ? (
          <span role="status" className="text-[var(--color-fg-subtle)]">
            {unavailableHint.text}
            <button
              type="button"
              className="ml-1 text-[var(--color-accent-text)] hover:underline"
              onClick={openPolish}
            >
              {unavailableHint.action}
            </button>
          </span>
        ) : undefined}
      >
        {available && prefs.smartAutoIntent && (
          <Button size="sm" variant="text" onClick={() => setConfigOpen(true)}>
            {simple ? t("dictation.modelRows.triggerScope") : t("dictation.modelRows.configure")}
          </Button>
        )}
        <Switch
          id="smart-text-auto-intent"
          checked={available && prefs.smartAutoIntent}
          disabled={!available}
          onChange={(checked) => void patch({ smartAutoIntent: checked })}
        />
      </Row>
      <AutoIntentConfigModal
        open={configOpen}
        onClose={() => setConfigOpen(false)}
        simple={simple}
      />
    </>
  );
}

/** 听写读取当前窗口文字时用的 OCR 模型；第三方 OCR 首次选择需要确认会发送截图。label 是「用途」页里按功能名显示的行名。 */
export function OcrModelRow({ label }: { label?: string } = {}) {
  const { t, locale } = useI18n();
  const resolvedLabel = label ?? t("dictation.modelRows.ocrModel");
  useModelCatalogRevision();
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const profiles = useProviderStore((state) => state.profiles);
  const executionMode = useExecutionModeStore((state) => state.mode);
  const [message, setMessage] = useState("");
  const [pending, setPending] = useState<OcrModelOption>();
  const models = ocrOptionsForScene("activeAppContext").filter(
    (option) => executionMode !== "local" || !option.remote,
  );
  const selected = models.find((option) => option.value === prefs.activeAppContextOcrModel);

  const select = async (model: OcrModelOption) => {
    setMessage("");
    if (model.remote && !prefs.activeAppContextOcrApprovedProviders.includes(model.providerId)) {
      setPending(model);
      return;
    }
    try {
      await patch({
        activeAppContextOcrModel: model.value,
        activeAppContextOcrEngine: model.value === "local-ppocr-v6-tiny" ? "ppocr" : "system",
      });
    } catch (error) {
      setMessage(t("dictation.modelRows.ocrSwitchFailed", { error: String(error) }));
    }
  };

  const approve = async () => {
    if (!pending) return;
    setMessage("");
    try {
      await patch({
        activeAppContextOcrModel: pending.value,
        activeAppContextOcrEngine: "system",
        activeAppContextOcrApprovedProviders: Array.from(new Set([
          ...prefs.activeAppContextOcrApprovedProviders,
          pending.providerId,
        ])),
      });
      setPending(undefined);
    } catch (error) {
      setMessage(t("dictation.modelRows.ocrSwitchFailed", { error: String(error) }));
    }
  };

  return (
    <>
      <Row
        label={resolvedLabel}
        hint={selected?.remote
          ? t("dictation.modelRows.ocrHintRemote")
          : selected?.value === "local-ppocr-v6-tiny"
            ? t("dictation.modelRows.ocrHintPpocr")
            : t("dictation.modelRows.ocrHintSystem")}
        message={message && <span role="alert" className="text-[var(--color-err)]">{message}</span>}
      >
        <Select
          className={ROW_CONTROL_W}
          aria-label={resolvedLabel}
          value={prefs.activeAppContextOcrModel}
          renderOptionIcon={(optionValue) => {
            const option = models.find((item) => item.value === optionValue);
            if (!option) return null;
            const target = option.remote
              ? (profiles.find((profile) => profile.id === option.providerId) ?? option.providerId)
              : "local";
            return <ProviderIcon provider={target} className="h-[15px] w-[15px] text-[var(--color-fg-subtle)]" />;
          }}
          onChange={(event) => {
            const model = models.find((option) => option.value === event.target.value);
            if (model) void select(model);
          }}
        >
          {!selected && <option value={prefs.activeAppContextOcrModel} disabled>{t("dictation.modelRows.ocrUnavailable")}</option>}
          {models.map((model) => (
            <option key={model.value} value={model.value}>
              {localizeModelLabel(model.value, model.label, locale)}
            </option>
          ))}
        </Select>
      </Row>
      <Modal
        open={Boolean(pending)}
        onClose={() => setPending(undefined)}
        title={t("dictation.modelRows.ocrConfirmTitle")}
        showCloseButton={false}
        className="max-w-[460px]"
        footer={
          <>
            <Button size="sm" autoFocus onClick={() => setPending(undefined)}>{t("dictation.common.cancel")}</Button>
            <Button size="sm" variant="primary" onClick={() => void approve()}>{t("dictation.modelRows.ocrConfirmOk")}</Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {t("dictation.modelRows.ocrConfirmBody", {
            label: pending ? localizeModelLabel(pending.value, pending.label, locale) : "",
          })}
        </p>
        {message && <p role="alert" className="mt-3 text-xs text-[var(--color-err)]">{message}</p>}
      </Modal>
    </>
  );
}
