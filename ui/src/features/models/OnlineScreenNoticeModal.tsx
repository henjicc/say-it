import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { CheckField } from "@/components/ui/Field";
import { Modal } from "@/components/ui/Modal";
import { useT } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useProviderStore, type ProviderProfile } from "@/store/useProviderStore";
import { adapterOf, llmModelLabel } from "./recommendedLlmModels";

export interface ResolvedOnlineLlm {
  providerId: string;
  model: string;
  label: string;
  profile: ProviderProfile;
}

/**
 * 解析目标模型是否为在线大模型。
 * 本地整理模型（`polish` 能力）或未找到可用在线供应商时返回 `null`，不触发在线隐私提醒。
 */
export function resolveOnlineLlm(
  providerId: string,
  model: string,
  profiles: readonly ProviderProfile[],
  defaultLlmId: string,
): ResolvedOnlineLlm | null {
  const effectiveProviderId = providerId === "default" ? defaultLlmId : providerId;
  if (!effectiveProviderId) return null;
  const profile = profiles.find((item) => item.id === effectiveProviderId && item.enabled);
  if (!profile) return null;
  if (profile.capabilities.includes("polish")) return null;
  if (!profile.capabilities.includes("llm")) return null;
  const effectiveModel = model.trim() || String(profile.config?.model ?? "").trim();
  const modelDisplay = effectiveModel ? llmModelLabel(profile, effectiveModel) : "";
  const providerDisplay = localizeProviderName(profile.id, profile.displayName);
  const label = modelDisplay ? `${providerDisplay} · ${modelDisplay}` : providerDisplay;
  return {
    providerId: profile.id,
    model: effectiveModel,
    label,
    profile,
  };
}

/**
 * 与后端 `resolve_assistant_capabilities` 同口径判断模型是否支持多模态视觉看屏截图。
 */
export function isVisionCapableLlm(profile: ProviderProfile, model: string): boolean {
  if (profile.kind.startsWith("acp:")) {
    const snapshot = profile.config?.acpSnapshot as { supportsImage?: unknown } | undefined;
    return typeof snapshot?.supportsImage === "boolean" ? snapshot.supportsImage : true;
  }
  const lowerModel = (model.trim() || String(profile.config?.model ?? "").trim()).toLowerCase();
  if (!lowerModel) return false;
  if (adapterOf(profile.kind) === "deepseek") {
    return lowerModel.includes("flash");
  }
  return (
    lowerModel.includes("gpt-4o")
    || lowerModel.includes("gpt-4.1")
    || lowerModel.includes("gpt-5")
    || lowerModel.includes("claude")
    || lowerModel.includes("gemini")
    || lowerModel.includes("glm-5v")
    || lowerModel.includes("glm-5.4")
    || lowerModel.includes("glm-5-4")
    || lowerModel.includes("qwen4-max")
    || lowerModel.includes("qwen4-35b-a3b")
    || lowerModel.includes("minimax-m4")
    || lowerModel.includes("minimax-m3.1-flash")
    // V4.1 Flash 在各供应商均支持图片，V4 Flash 与 V4 Pro 只支持文字，不能按 flash 匹配。
    || lowerModel.includes("deepseek-v4.1-flash")
    || lowerModel.includes("deepseek-v4-1-flash")
    || lowerModel.includes("omni")
    || lowerModel.includes("vl")
  );
}

export type OnlineScreenNoticeKind =
  | "polish-switch"
  | "polish-toggle"
  | "assistant-vision-switch"
  | "assistant-vision-toggle"
  | "assistant-text-switch"
  | "default-both-switch";

export interface OnlineScreenNoticeRequest {
  kind: OnlineScreenNoticeKind;
  modelLabel: string;
  /** 仅用于 `polish-switch` 区分语音润色与智能助手回退文字的文案措辞。 */
  contextLabel?: string;
}

function renderWithBoldModel(template: string, modelLabel: string) {
  const [before, after = ""] = template.split("{model}");
  return (
    <>
      {before}
      <strong className="font-semibold text-[var(--color-fg)]">{modelLabel}</strong>
      {after}
    </>
  );
}

function noticeCopy(request: OnlineScreenNoticeRequest, t: ReturnType<typeof useT>) {
  const ctxName = request.contextLabel || t("models.screenNotice.defaultContextName");
  switch (request.kind) {
    case "polish-switch":
      return {
        title: t("models.screenNotice.polishSwitchTitle"),
        main: renderWithBoldModel(t("models.screenNotice.polishSwitchMain", { ctxName }), request.modelLabel),
        sub: t("models.screenNotice.polishSwitchSub"),
        disableLabel: t("models.screenNotice.disableScreen"),
        confirmLabel: t("models.screenNotice.confirmSwitch"),
        hasDisableAction: true,
      };
    case "polish-toggle":
      return {
        title: t("models.screenNotice.polishToggleTitle", { ctxName }),
        main: renderWithBoldModel(t("models.screenNotice.polishToggleMain"), request.modelLabel),
        sub: t("models.screenNotice.polishToggleSub"),
        disableLabel: "",
        confirmLabel: t("models.screenNotice.confirmEnable"),
        hasDisableAction: false,
      };
    case "assistant-vision-switch":
      return {
        title: t("models.screenNotice.assistantVisionSwitchTitle"),
        main: renderWithBoldModel(t("models.screenNotice.assistantVisionSwitchMain"), request.modelLabel),
        sub: t("models.screenNotice.assistantVisionSwitchSub"),
        disableLabel: t("models.screenNotice.disableScreenshot"),
        confirmLabel: t("models.screenNotice.confirmSwitch"),
        hasDisableAction: true,
      };
    case "assistant-vision-toggle":
      return {
        title: t("models.screenNotice.assistantVisionToggleTitle"),
        main: renderWithBoldModel(t("models.screenNotice.assistantVisionToggleMain"), request.modelLabel),
        sub: t("models.screenNotice.assistantVisionToggleSub"),
        disableLabel: "",
        confirmLabel: t("models.screenNotice.confirmEnable"),
        hasDisableAction: false,
      };
    case "assistant-text-switch":
      return {
        title: t("models.screenNotice.assistantTextSwitchTitle"),
        main: renderWithBoldModel(t("models.screenNotice.assistantTextSwitchMain", { ctxName }), request.modelLabel),
        sub: t("models.screenNotice.assistantTextSwitchSub"),
        disableLabel: t("models.screenNotice.disableScreen"),
        confirmLabel: t("models.screenNotice.confirmSwitch"),
        hasDisableAction: true,
      };
    case "default-both-switch":
      return {
        title: t("models.screenNotice.defaultBothSwitchTitle"),
        main: renderWithBoldModel(t("models.screenNotice.defaultBothSwitchMain"), request.modelLabel),
        sub: t("models.screenNotice.defaultBothSwitchSub"),
        disableLabel: t("models.screenNotice.disableScreen"),
        confirmLabel: t("models.screenNotice.confirmSwitch"),
        hasDisableAction: true,
      };
  }
}

export function OnlineScreenNoticeModal({
  request,
  onClose,
  onConfirm,
  onDisableAndSwitch,
}: {
  request: OnlineScreenNoticeRequest | null;
  onClose: () => void;
  onConfirm: (dontRemind: boolean) => void;
  onDisableAndSwitch?: (dontRemind: boolean) => void;
}) {
  const t = useT();
  const [dontRemind, setDontRemind] = useState(false);

  useEffect(() => {
    if (request) setDontRemind(false);
  }, [request]);

  const copy = request ? noticeCopy(request, t) : null;

  return (
    <Modal
      open={Boolean(request)}
      onClose={onClose}
      title={copy?.title}
      className="max-w-[436px]"
      footer={copy && (
        <div className="flex w-full flex-wrap items-center justify-between gap-3">
          <CheckField
            checked={dontRemind}
            onChange={setDontRemind}
            className="gap-2 text-xs text-[var(--color-fg-subtle)]"
          >
            {t("models.screenNotice.dontRemind")}
          </CheckField>
          <div className="flex items-center justify-end gap-2">
            <Button
              size="sm"
              variant={copy.hasDisableAction ? "text" : "ghost"}
              onClick={onClose}
            >
              {t("models.common.cancel")}
            </Button>
            {copy.hasDisableAction && onDisableAndSwitch && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => onDisableAndSwitch(dontRemind)}
              >
                {copy.disableLabel}
              </Button>
            )}
            <Button
              size="sm"
              variant="primary"
              autoFocus
              onClick={() => onConfirm(dontRemind)}
            >
              {copy.confirmLabel}
            </Button>
          </div>
        </div>
      )}
    >
      {copy && (
        <div className="space-y-2.5">
          <p className="text-[13.5px] leading-[1.6] text-[var(--color-fg)]">
            {copy.main}
          </p>
          <p className="text-xs leading-[1.6] text-[var(--color-fg-subtle)]">
            {copy.sub}
          </p>
        </div>
      )}
    </Modal>
  );
}

/**
 * 语音润色「看屏识词 / 软件上下文」开关的统一在线模型提醒钩子。
 * 本地模型直接放行，仅当前生效模型为在线大模型且未勾选不再提醒时弹出确认。
 */
export function useActiveAppContextToggle(contextLabel: string) {
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const profiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const [notice, setNotice] = useState<OnlineScreenNoticeRequest | null>(null);

  const toggle = (checked: boolean) => {
    if (!checked || prefs.activeAppContextOnlineNoticeDismissed) {
      void patch({ activeAppContextEnabled: checked });
      return;
    }
    const online = resolveOnlineLlm(
      prefs.smartLlmProviderId,
      prefs.smartLlmModel,
      profiles,
      defaultLlmId,
    );
    if (!online) {
      void patch({ activeAppContextEnabled: true });
      return;
    }
    setNotice({ kind: "polish-toggle", modelLabel: online.label, contextLabel });
  };

  const modal = (
    <OnlineScreenNoticeModal
      request={notice}
      onClose={() => setNotice(null)}
      onConfirm={(dontRemind) => {
        setNotice(null);
        void patch({
          activeAppContextEnabled: true,
          ...(dontRemind ? { activeAppContextOnlineNoticeDismissed: true } : {}),
        });
      }}
    />
  );

  return { toggle, modal };
}
