import { useSyncExternalStore } from "react";
import { CMD, cmd } from "@/lib/tauri";
import { audioPrice, FREE_PRICE, tokenPrice, type ModelPrice, type SdkPricing } from "@/features/models/pricing";

export interface ModelInfo {
  id: string; label: string; providerId: string; category: string; protocol: string;
  supportsVocabulary: boolean; supportsContext: boolean; supportsAlignmentTimestamps: boolean;
  emitsPartialResults: boolean; shownByDefault?: boolean; scenes: string[];
  isDefaultRealtime: boolean; isDefaultFile: boolean; isQwenRealtime: boolean;
  isQwenFile: boolean; isQwenShortAudioFile: boolean; isFunasrFlashFile: boolean;
  capabilityId?: string;
  translationLanguages?: readonly string[];
  fileRecognitionLimits?: { maxBytes: number; extensions: string[] };
}
export type AsrModelMode = "realtime" | "nonRealtime";
export interface AsrModelOption {
  value: string;
  label: string;
  providerId: string;
  providerLabel?: string;
  filterProviderId?: string;
  filterProviderLabel?: string;
  mode?: AsrModelMode;
  price?: ModelPrice;
  shownByDefault?: boolean;
}
export interface OcrModelOption extends AsrModelOption {
  providerId: string;
  remote: boolean;
}
interface CatalogProvider {
  id: string;
  kind: string;
  displayName: string;
  capabilities: string[];
  enabled: boolean;
}
export interface ModelCatalogResponse {
  version: number; defaultRealtimeModel: string; defaultFileModel: string; models: ModelInfo[];
  providers: { profiles?: CatalogProvider[]; defaults?: Record<string, string> };
  pricing: SdkPricing;
}

let catalog: ModelCatalogResponse | null = null;
let catalogRevision = 0;
const catalogListeners = new Set<() => void>();

export async function loadModelCatalog(): Promise<ModelCatalogResponse> {
  catalog = await cmd<ModelCatalogResponse>(CMD.getModelCatalog);
  if (!catalog.models.length) throw new Error("后端模型目录为空");
  return catalog;
}

export function notifyModelCatalogUpdated() {
  catalogRevision += 1;
  catalogListeners.forEach((listener) => listener());
}

export function useModelCatalogRevision() {
  return useSyncExternalStore(
    (listener) => {
      catalogListeners.add(listener);
      return () => catalogListeners.delete(listener);
    },
    () => catalogRevision,
    () => catalogRevision,
  );
}
export function currentCatalog(): ModelCatalogResponse {
  if (!catalog) throw new Error("模型目录尚未加载");
  return catalog;
}
/** 目录尚未加载（如单元测试）时没有价格。 */
export function sdkPricing(): SdkPricing | undefined { return catalog?.pricing; }
export function modelInfo(id: string) { return catalog?.models.find((item) => item.id === id.trim()); }
export function asrModelMode(item: Pick<ModelInfo, "category">): AsrModelMode | undefined {
  if (item.category === "realtime") return "realtime";
  if (item.category === "file") return "nonRealtime";
  return undefined;
}
export function asrModelModeLabel(mode: AsrModelMode): string {
  return mode === "realtime" ? "实时" : "非实时";
}
/** 去掉插件名称里自带的识别方式后缀；识别方式用单独的标签显示。 */
export function asrModelBaseLabel(item: Pick<ModelInfo, "label">): string {
  return item.label.replace(/\s*[（(](?:实时|非实时)[）)]\s*$/u, "");
}
export function isLocalAsrModel(item: Pick<ModelInfo, "category" | "protocol">): boolean {
  return Boolean(asrModelMode(item))
    && (item.protocol === "builtin-macos-speech" || item.protocol.startsWith("local-"));
}
export function catalogModelPrice(item: ModelInfo): ModelPrice | undefined {
  if (isLocalAsrModel(item)) return FREE_PRICE;
  const pricing = item.capabilityId ? sdkPricing()?.capabilities[item.capabilityId] : undefined;
  if (item.category === "translation") {
    return item.protocol === "sdk-capability-translation" && pricing?.billing === "tokens" ? tokenPrice(pricing) : undefined;
  }
  return audioPrice(pricing);
}
export function optionsForScene(scene: string): AsrModelOption[] {
  const current = currentCatalog();
  const providerNames = new Map(
    (current.providers.profiles || []).map((provider) => [provider.id, provider.displayName]),
  );
  return current.models.filter((item) => item.scenes.includes(scene)).map((item) => {
    const local = isLocalAsrModel(item);
    return {
      value: item.id,
      label: asrModelBaseLabel(item),
      providerId: item.providerId,
      providerLabel: providerNames.get(item.providerId) || item.providerId,
      filterProviderId: local ? "local" : undefined,
      filterProviderLabel: local ? "本地" : undefined,
      mode: asrModelMode(item),
      price: catalogModelPrice(item),
      shownByDefault: item.shownByDefault ?? true,
    };
  });
}
export function ocrOptionsForScene(scene: string): OcrModelOption[] {
  const current = currentCatalog();
  const providers = (current.providers.profiles || []).filter(
    (provider) => provider.enabled && provider.capabilities.includes("ocr"),
  );
  const byProvider = new Map(providers.map((provider) => [provider.id, provider]));
  const explicit = current.models
    .filter((item) => item.category === "ocr" && item.scenes.includes(scene))
    .map((item) => {
      const provider = byProvider.get(item.providerId);
      return {
        value: item.id,
        label: item.label,
        providerId: item.providerId,
        remote: provider?.kind.startsWith("plugin:") ?? false,
      };
    });
  const explicitProviders = new Set(explicit.map((option) => option.providerId));
  const implicit = providers
    .filter((provider) => !explicitProviders.has(provider.id))
    .map((provider) => ({
      value: provider.id,
      label: provider.displayName,
      providerId: provider.id,
      remote: provider.kind.startsWith("plugin:"),
    }));
  return [...implicit, ...explicit];
}
export const supportsAlignmentTimestamps = (id: string) => modelInfo(id)?.supportsAlignmentTimestamps ?? false;
/** 场景内可用于文稿对齐的模型名，供提示文案直接列举，避免硬编码供应商名。 */
export function timestampCapableLabels(scene: string): string[] {
  return currentCatalog()
    .models.filter((item) => item.scenes.includes(scene) && item.supportsAlignmentTimestamps)
    .map((item) => item.label);
}
export const isQwenRealtimeModel = (id: string) => modelInfo(id)?.isQwenRealtime ?? false;
export const isQwenFileModel = (id: string) => modelInfo(id)?.isQwenFile ?? false;
export const isQwenShortAudioFileModel = (id: string) => modelInfo(id)?.isQwenShortAudioFile ?? false;
export const isFunAsrFlashFileModel = (id: string) => modelInfo(id)?.isFunasrFlashFile ?? false;
export const defaultRealtimeModel = () => currentCatalog().defaultRealtimeModel;
export const defaultFileModel = () => currentCatalog().defaultFileModel;
