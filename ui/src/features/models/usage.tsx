import { createContext, useContext } from "react";
import { isLocalProviderTarget } from "@/components/ui/ProviderIcon";
import {
  catalogModelPrice,
  catalogModels,
  optionsForScene,
  sdkPricing,
  useModelCatalogRevision,
  type AsrModelOption,
} from "@/features/asr/modelRegistry";
import { TRANSLATION_MODEL_OPTIONS, TRANSLATION_PROVIDER_ID } from "@/features/translation/models";
import { useT } from "@/i18n";
import { localizeModelLabel, localizeProviderFieldLabel, localizeProviderName } from "@/i18n/catalog";
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore, type ProviderCapability } from "@/store/useProviderStore";
import { useUiStore } from "@/store/useUiStore";
import type { ModelPickerOption } from "./ModelPicker";
import { tokenPrice } from "./pricing";
import { isAcpProvider, isManagedProvider, isModelOffered, providerReady, providerSecretFields } from "./providerModels";

/**
 * 各功能用哪个模型，在模型页「用途」和各功能页都能直接选，写的是同一份设置。
 * 少数设置只在「用途」页里才直接写回存储（对应功能页没打开时）。
 */
const UsageEditContext = createContext(false);

export function UsageEditScope({ children }: { children: React.ReactNode }) {
  return <UsageEditContext.Provider value>{children}</UsageEditContext.Provider>;
}

/** 是否渲染在「用途」页里。 */
export function useInUsagePage(): boolean {
  return useContext(UsageEditContext);
}

/** 场景下拉框里的识别模型：按运行模式、供应商密钥与显示开关过滤，当前选中的始终保留。 */
export function useOfferedAsrOptions(options: readonly AsrModelOption[], selected: string): AsrModelOption[] {
  useT();
  useModelCatalogRevision();
  const profiles = useProviderStore((state) => state.profiles);
  const mode = useExecutionModeStore((state) => state.mode);
  return options.filter((option) => {
    const profile = profiles.find((item) => item.id === option.providerId);
    const local = isLocalProviderTarget(profile ?? option.providerId);
    if (mode === "local" && !local) return false;
    if (mode === "cloud" && local) return false;
    return option.value === selected
      || isModelOffered(profile, option.value, option.shownByDefault ?? true, "asr");
  });
}

/**
 * 内置 Qwen-MT 的 SDK 能力模块 ID 为 `bailian.translation.<模型>`（SDK `BAILIAN_QWEN_MT_PRESETS` 的 moduleId），
 * 与运行时注册的翻译模块一致。
 */
export function translationPrice(model: string) {
  const pricing = sdkPricing()?.capabilities[`bailian.translation.${model}`];
  return pricing?.billing === "tokens" ? tokenPrice(pricing) : undefined;
}

/** 专用翻译模型按运行模式、供应商密钥与显示开关过滤，当前选中的始终保留。 */
export function useOfferedTranslationOptions(selected: string): Array<ModelPickerOption & { providerId: string }> {
  useT();
  useModelCatalogRevision();
  const profiles = useProviderStore((state) => state.profiles);
  const mode = useExecutionModeStore((state) => state.mode);
  if (mode === "local") return [];
  const rawProvider = profiles.find((profile) => profile.id === TRANSLATION_PROVIDER_ID);
  const providerLabel = rawProvider ? localizeProviderName(rawProvider.id, rawProvider.displayName) : undefined;
  return [
    ...TRANSLATION_MODEL_OPTIONS.map(({ value, label }) => ({
      value,
      label,
      providerId: TRANSLATION_PROVIDER_ID,
      providerLabel,
      price: translationPrice(value),
    })),
    ...optionsForScene("subtitleTranslation"),
  ].filter((option) => option.value === selected
    || isModelOffered(profiles.find((profile) => profile.id === option.providerId), option.value, true, "translation"));
}

/** 当前是否已安装并启用了提供同声传译能力的插件模型。 */
export function hasLiveInterpretCatalogModels(): boolean {
  return catalogModels().some((model) => model.category === "liveInterpret");
}

/** 同声传译模型选项：按运行模式、复用供应商密钥与显示开关过滤，当前选中的始终保留。 */
export function useOfferedLiveInterpretOptions(
  selected: string,
): Array<ModelPickerOption & { providerId: string; pluginProviderId: string }> {
  useT();
  useModelCatalogRevision();
  const profiles = useProviderStore((state) => state.profiles);
  const mode = useExecutionModeStore((state) => state.mode);
  if (mode === "local") return [];
  return catalogModels()
    .filter((model) => model.category === "liveInterpret")
    .map((model) => {
      const hostProviderId = model.credentialProviderId || model.providerId;
      const hostProfile = profiles.find((profile) => profile.id === hostProviderId);
      const providerLabel = hostProfile
        ? localizeProviderName(hostProfile.id, hostProfile.displayName)
        : localizeProviderName(hostProviderId, hostProviderId);
      return {
        value: model.id,
        label: localizeModelLabel(model.id, model.label),
        providerId: hostProviderId,
        pluginProviderId: model.providerId,
        providerLabel,
        price: catalogModelPrice(model),
        shownByDefault: model.shownByDefault ?? true,
        hostProfile,
      };
    })
    .filter((option) => option.value === selected
      || isModelOffered(option.hostProfile, option.value, option.shownByDefault))
    .map(({ hostProfile: _hostProfile, shownByDefault: _shown, ...option }) => option);
}

/** 当前选择不能用时，返回写在用途行下方的原因和处理入口；能用时返回 null。 */
export function useUsageIssue(
  providerId: string | undefined,
  modelKnown = true,
  capability?: ProviderCapability,
): React.ReactNode {
  const t = useT();
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const resolvedProviderId = providerId === "default" ? (defaultLlmId || undefined) : providerId;
  const profile = useProviderStore((state) => state.profiles.find((item) => item.id === resolvedProviderId));
  const mode = useExecutionModeStore((state) => state.mode);
  if (mode === "local") {
    const isLocal = Boolean(resolvedProviderId && isLocalProviderTarget(profile ?? resolvedProviderId));
    if (!isLocal) {
      return (
        <span role="status" className="text-[var(--color-fg-subtle)]">
          {t("models.usage.localModePaused")}
          <button
            type="button"
            className="ml-1 text-[var(--color-accent-text)] hover:underline"
            onClick={() => useUiStore.getState().openModels("local")}
          >
            {t("models.usage.goInstall")}
          </button>
        </span>
      );
    }
  }
  const providerName = profile ? localizeProviderName(profile.id, profile.displayName) : "";
  if (resolvedProviderId) {
    if (profile && !profile.enabled) {
      if (profile.capabilities.includes("polish")) {
        return (
          <span role="status" className="text-[var(--color-fg-subtle)]">
            {t("models.usage.polishDisabled", { name: providerName })}
            <button
              type="button"
              className="ml-1 text-[var(--color-accent-text)] hover:underline"
              onClick={() => useUiStore.getState().openModels("local")}
            >
              {t("models.usage.goEnable")}
            </button>
          </span>
        );
      }
      if (isManagedProvider(profile)) {
        return <span role="status" className="text-[var(--color-fg-subtle)]">{t("models.usage.providerDisabled", { name: providerName })}</span>;
      }
    }
    if (!profile && resolvedProviderId.startsWith("local-")) {
      return (
        <span role="status" className="text-[var(--color-fg-subtle)]">
          {t("models.usage.localMissing")}
          <button
            type="button"
            className="ml-1 text-[var(--color-accent-text)] hover:underline"
            onClick={() => useUiStore.getState().openModels("local")}
          >
            {t("models.usage.manageLocalModels")}
          </button>
        </span>
      );
    }
  }
  if (!modelKnown) return <span role="status" className="text-[var(--color-err)]">{t("models.usage.modelRetired")}</span>;
  if (!profile || !isManagedProvider(profile) || providerReady(profile, capability)) return null;
  if (isAcpProvider(profile)) {
    return (
      <span role="status" className="text-[var(--color-err)]">
        {t("models.usage.acpNotReady", { name: providerName })}
        <button type="button" className="ml-1 text-[var(--color-accent-text)] hover:underline" onClick={() => useUiStore.getState().openModels(`provider:${profile.id}`)}>
          {t("models.usage.goConfigure")}
        </button>
      </span>
    );
  }
  const secretField = capability ? providerSecretFields(profile, capability)[0] : undefined;
  const missingKey = secretField
    ? localizeProviderFieldLabel(profile.id, secretField.key, secretField.label)
    : t("models.usage.defaultSecretLabel");
  return (
    <span role="status" className="text-[var(--color-err)]">
      {t("models.usage.missingSecret", { name: providerName, key: missingKey })}
      <button type="button" className="ml-1 text-[var(--color-accent-text)] hover:underline" onClick={() => useUiStore.getState().openModels(`provider:${profile.id}`)}>
        {t("models.usage.goConfigure")}
      </button>
    </span>
  );
}

/** 识别模型的用途提示：插件模型不在内置目录里，按场景选项判断是否仍然存在。 */
export function useAsrUsageIssue(model: string, scenes: readonly string[]): React.ReactNode {
  useModelCatalogRevision();
  const option = scenes.flatMap((scene) => optionsForScene(scene)).find((item) => item.value === model);
  return useUsageIssue(option?.providerId, Boolean(option), "asr");
}
