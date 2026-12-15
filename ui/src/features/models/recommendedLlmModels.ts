import catalog from "~shared/llm-recommended-models.json";
import type { ProviderProfile } from "@/store/useProviderStore";

type RecommendedModel = { id: string; label: string; shownByDefault?: boolean };

const adapters: Record<string, RecommendedModel[] | undefined> = catalog.adapters;

const BUILTIN_LLM_ADAPTERS: Record<string, string> = {
  "sdk:bailian": "bailian",
  "sdk:volcengine": "volcengine",
  "sdk:siliconflow": "siliconflow",
};

/** 与后端 `llm_adapter` 一致：内置百炼、火山引擎、硅基流动各走自家适配器，其余取 `llm:` 之后的部分。 */
export function adapterOf(kind: string): string {
  return BUILTIN_LLM_ADAPTERS[kind] ?? kind.replace(/^llm:/, "");
}

/** 供应商的预设大模型目录；后端按同一份目录把它们补进模型列表。 */
export function recommendedLlmModels(kind: string): RecommendedModel[] {
  return adapters[adapterOf(kind)] ?? [];
}

export function findRecommendedLlmModel(profile: ProviderProfile, name: string): RecommendedModel | undefined {
  return recommendedLlmModels(profile.kind).find((model) => model.id === name);
}

/** 是否为目录登记的预设模型（不论是否默认显示）；用于区分用户手动添加的自定义模型。 */
export function isPresetLlmModel(profile: ProviderProfile, name: string): boolean {
  return Boolean(findRecommendedLlmModel(profile, name));
}

/** 是否为默认显示的主力推荐模型。 */
export function isRecommendedLlmModel(profile: ProviderProfile, name: string): boolean {
  const model = findRecommendedLlmModel(profile, name);
  return Boolean(model) && model?.shownByDefault !== false;
}

/** 预设模型用规范的英文显示名，ACP 模型优先展示 Agent 声明的名称，其余直接显示模型 ID。 */
export function llmModelLabel(profile: ProviderProfile, name: string): string {
  const acpLabels = profile.config?.acpModelLabels;
  if (acpLabels && typeof acpLabels === "object") {
    const label = (acpLabels as Record<string, unknown>)[name];
    if (typeof label === "string" && label.trim()) return label.trim();
  }
  return findRecommendedLlmModel(profile, name)?.label ?? name;
}
