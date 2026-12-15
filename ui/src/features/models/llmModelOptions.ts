import type { ExecutionMode } from "@/lib/tauri";
import { t } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import type {
  LlmModelAvailability,
  LlmModelConfig,
  LlmModelSource,
  LlmReasoningEffort,
  ProviderProfile,
} from "@/store/useProviderStore";
import type { ModelPickerOption } from "./ModelPicker";
import { isAcpProvider, isModelOffered } from "./providerModels";
import { sdkPricing } from "@/features/asr/modelRegistry";
import { tokenPrice } from "./pricing";
import { adapterOf, findRecommendedLlmModel, llmModelLabel } from "./recommendedLlmModels";

export const FOLLOW_DEFAULT_LLM_OPTION: ModelPickerOption = {
  value: "default",
  get label() {
    return t("models.llm.followDefault");
  },
  providerId: "default",
  get providerLabel() {
    return t("models.llm.defaultProvider");
  },
};

/**
 * 本地 SayIt-Polish 模型的选项，可用于听写整理、选区编辑、翻译与字幕 AI 优化。
 */
export function localPolishModelOptions(profiles: ProviderProfile[]): ModelPickerOption[] {
  const localLabel = t("models.source.localShort");
  return profiles
    .filter((profile) => profile.enabled && profile.capabilities.includes("polish"))
    .map((profile) => {
      const displayName = localizeProviderName(profile.id, profile.displayName);
      return {
        value: llmModelValue(profile.id, ""),
        // 触发按钮与分组里都用图标/分组标识本地来源，名称不再重复「本地」前缀。
        label: displayName.replace(/^(?:本地|Local)\s*/iu, "") || displayName,
        providerId: profile.id,
        providerLabel: localLabel,
        filterProviderId: "local",
        filterProviderLabel: localLabel,
      };
    });
}

export type ThinkingLevel = "zero" | "low" | "high";

export const THINKING_OPTIONS: { key: ThinkingLevel; label: string }[] = [
  { key: "zero", get label() { return t("models.thinking.off"); } },
  { key: "low", get label() { return t("models.thinking.low"); } },
  { key: "high", get label() { return t("models.thinking.high"); } },
];

/** 与后端 `normalized_reasoning_effort` 一致：只有关闭、低、高三档。 */
export function thinkingLevel(value: unknown): ThinkingLevel {
  if (value === "low") return "low";
  if (value === "medium" || value === "high") return "high";
  return "zero";
}

const isSource = (value: unknown): value is LlmModelSource => value === "remote" || value === "manual";
const isAvailability = (value: unknown): value is LlmModelAvailability =>
  value === "available" || value === "missing" || value === "unknown";

export function manualLlmModel(name: string): LlmModelConfig {
  return { name, source: "manual", availability: "unknown", reasoningEffort: "zero", temperature: 0.1, maxTokens: null };
}

/** 读出供应商配置里的大模型列表；供应商当前模型不在列表里时补成手动项。 */
export function llmModelsFromProfile(profile: ProviderProfile): LlmModelConfig[] {
  const rawModels = Array.isArray(profile.config?.models) ? profile.config.models : [];
  const models: LlmModelConfig[] = [];
  const isAcp = isAcpProvider(profile);
  for (const value of rawModels) {
    if (!value || typeof value !== "object") continue;
    const raw = value as Record<string, unknown>;
    const name = typeof raw.name === "string" ? raw.name.trim() : "";
    if (!name || models.some((model) => model.name === name)) continue;
    const reasoningEffort = isAcp
      ? (typeof raw.reasoningEffort === "string" ? raw.reasoningEffort.trim() : "")
      : thinkingLevel(raw.reasoningEffort);
    models.push({
      name,
      source: isSource(raw.source) ? raw.source : "manual",
      availability: isAvailability(raw.availability) ? raw.availability : "unknown",
      reasoningEffort,
      temperature: raw.temperature === null ? null : typeof raw.temperature === "number" ? raw.temperature : 0.1,
      maxTokens: typeof raw.maxTokens === "number" ? raw.maxTokens : null,
    });
  }
  const current = String(profile.config?.model ?? "").trim();
  if (current && !models.some((model) => model.name === current)) models.push(manualLlmModel(current));
  return models.sort((left, right) => left.name.localeCompare(right.name));
}

/** 大模型列表可能有上百个，没设过显示开关时只显示当前模型、主力推荐项与用户手动添加的自定义模型；ACP 模型数量精简，默认全部显示。 */
export function llmModelShownByDefault(profile: ProviderProfile, model: LlmModelConfig): boolean {
  if (isAcpProvider(profile)) return true;
  if (String(profile.config?.model ?? "").trim() === model.name) return true;
  const preset = findRecommendedLlmModel(profile, model.name);
  if (preset) return preset.shownByDefault !== false;
  return model.source === "manual";
}

export const llmModelValue = (providerId: string, model: string) => JSON.stringify([providerId, model]);

/** 当前已选的大模型或本地润色模型不在可选列表时，生成可读的兜底显示文案，避免漏出 JSON 编码。 */
export function unavailableLlmLabel(
  providerId: string,
  model: string,
  allProfiles: readonly ProviderProfile[],
): string | undefined {
  if (!providerId || providerId === "default") return undefined;
  const profile = allProfiles.find((item) => item.id === providerId);
  if (profile) {
    const displayName = localizeProviderName(profile.id, profile.displayName);
    if (profile.capabilities.includes("polish")) {
      return t("models.llm.disabledSuffix", { name: displayName });
    }
    const modelName = model ? llmModelLabel(profile, model) : "";
    return t("models.llm.disabledSuffix", { name: modelName ? `${displayName} · ${modelName}` : displayName });
  }
  if (providerId.startsWith("local-")) return t("models.llm.localDisabled");
  return model ? t("models.llm.unavailableSuffix", { name: model }) : t("models.llm.unavailableSelect");
}

export function llmPrice(adapter: string, model: string) {
  const sdkProviderId = adapter === "gemini" ? "google-ai-studio" : adapter;
  const pricing = sdkPricing()?.llm[sdkProviderId]?.[model];
  return pricing && tokenPrice(pricing);
}

/** 用途下拉框里的大模型：只列已配置且设为显示的；当前选中的即使被隐藏也保留，避免下拉框显示空白。 */
export function llmModelPickerOptions(
  profiles: readonly ProviderProfile[],
  selected?: string,
  options?: { excludeAcp?: boolean },
): ModelPickerOption[] {
  const filtered = options?.excludeAcp
    ? profiles.filter((profile) => !isAcpProvider(profile))
    : profiles;
  return filtered.flatMap((profile) => llmModelsFromProfile(profile)
    .filter((model) => {
      const value = llmModelValue(profile.id, model.name);
      return value === selected || isModelOffered(profile, model.name, llmModelShownByDefault(profile, model), "llm");
    })
    .map((model) => {
      const acp = isAcpProvider(profile);
      return {
        value: llmModelValue(profile.id, model.name),
        label: llmModelLabel(profile, model.name),
        providerId: profile.id,
        providerLabel: localizeProviderName(profile.id, profile.displayName),
        price: acp ? undefined : llmPrice(adapterOf(profile.kind), model.name),
        badge: acp ? "ACP" : undefined,
      };
    }));
}

/** 按全局运行模式过滤并组装大模型选项：纯本地仅列本地润色模型，纯云端仅列云端大模型，自定义全量展示。 */
export function llmPickerOptionsForMode({
  mode,
  onlineProfiles,
  localOptions,
  selected,
  followOption = FOLLOW_DEFAULT_LLM_OPTION,
  prefixOptions = [],
  excludeAcp = false,
}: {
  mode: ExecutionMode;
  onlineProfiles: readonly ProviderProfile[];
  localOptions: readonly ModelPickerOption[];
  selected?: string;
  followOption?: ModelPickerOption | null;
  prefixOptions?: readonly ModelPickerOption[];
  excludeAcp?: boolean;
}): ModelPickerOption[] {
  if (mode === "local") {
    return [...localOptions];
  }
  const onlineOptions = llmModelPickerOptions(onlineProfiles, selected, { excludeAcp });
  const head = [...prefixOptions, ...(followOption ? [followOption] : [])];
  if (mode === "cloud") {
    return [...head, ...onlineOptions];
  }
  return [...head, ...localOptions, ...onlineOptions];
}
