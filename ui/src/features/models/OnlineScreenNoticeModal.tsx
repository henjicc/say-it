import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { CheckField } from "@/components/ui/Field";
import { Modal } from "@/components/ui/Modal";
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
  const label = modelDisplay ? `${profile.displayName} · ${modelDisplay}` : profile.displayName;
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

function noticeCopy(request: OnlineScreenNoticeRequest) {
  const ctxName = request.contextLabel || "看屏识词";
  switch (request.kind) {
    case "polish-switch":
      return {
        title: "使用在线模型时的屏幕文字说明",
        main: (
          <>
            当前已开启「{ctxName}」。切换为{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>{" "}
            后，听写时的窗口文字会随请求一并发送，以提升专有名词识别准确度。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件，并默认对常见敏感信息脱敏。",
        disableLabel: "切换并关闭看屏",
        confirmLabel: "确认切换",
        hasDisableAction: true,
      };
    case "polish-toggle":
      return {
        title: `开启${ctxName}`,
        main: (
          <>
            当前使用的是在线模型{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>
            。开启后，听写时的窗口文字会随请求发送，让专有名词和指代更准确。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件，并默认对常见敏感信息脱敏，可随时关闭。",
        disableLabel: "",
        confirmLabel: "确认开启",
        hasDisableAction: false,
      };
    case "assistant-vision-switch":
      return {
        title: "提问时将附带窗口截图",
        main: (
          <>
            当前已开启「提问时允许看屏截图」。切换为支持视觉的{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>{" "}
            后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件；如不希望发送截图，可选择下方「切换并关闭」。",
        disableLabel: "切换并关闭截图",
        confirmLabel: "确认切换",
        hasDisableAction: true,
      };
    case "assistant-vision-toggle":
      return {
        title: "开启提问时看屏截图",
        main: (
          <>
            当前智能助手使用的是支持视觉的在线模型{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>
            。开启后，提问时会发送当前窗口截图，帮助助手直接看懂屏幕内容。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件，可随时关闭。",
        disableLabel: "",
        confirmLabel: "确认开启",
        hasDisableAction: false,
      };
    case "assistant-text-switch":
      return {
        title: "提问时将附带窗口文字",
        main: (
          <>
            当前已开启「{ctxName}」。切换为{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>{" "}
            后，智能助手提问时会发送当前窗口文字帮助理解上下文。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件，并默认脱敏；选择「切换并关闭看屏」将同时关闭全局看屏识词。",
        disableLabel: "切换并关闭看屏",
        confirmLabel: "确认切换",
        hasDisableAction: true,
      };
    case "default-both-switch":
      return {
        title: "默认大模型将使用屏幕内容",
        main: (
          <>
            当前听写「看屏识词」与智能助手「看屏截图」均跟随默认大模型。切换为{" "}
            <strong className="font-semibold text-[var(--color-fg)]">{request.modelLabel}</strong>{" "}
            后，听写时的窗口文字与提问时的窗口截图会随请求发送。
          </>
        ),
        sub: "本机已自动跳过密码框与黑名单软件，并默认对文字脱敏；也可直接切换并关闭两项看屏开关。",
        disableLabel: "切换并关闭看屏",
        confirmLabel: "确认切换",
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
  const [dontRemind, setDontRemind] = useState(false);

  useEffect(() => {
    if (request) setDontRemind(false);
  }, [request]);

  const copy = request ? noticeCopy(request) : null;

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
            不再提醒
          </CheckField>
          <div className="flex items-center justify-end gap-2">
            <Button
              size="sm"
              variant={copy.hasDisableAction ? "text" : "ghost"}
              onClick={onClose}
            >
              取消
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
