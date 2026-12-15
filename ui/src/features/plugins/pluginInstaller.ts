import { loadModelCatalog } from "@/features/asr/modelRegistry";
import { hydrateModelOptions } from "@/features/asr/modelOptions";
import { CMD, cmd, type ModelPackState, type ModelResidencyStatus } from "@/lib/tauri";
import { useLiveInterpretStore } from "@/store/useLiveInterpretStore";
import { useProviderStore } from "@/store/useProviderStore";

export interface PluginSummary {
  id: string;
  name: string;
  description?: string;
  version: string;
  providerId: string;
  capabilities?: string[];
  credentialProviderId?: string;
  permissions: string[];
  models: string[];
  trust: "trusted" | "signed-untrusted" | "integrity-only" | "unsigned";
  actions: string[];
  hasBrowserSession: boolean;
  enabled: boolean;
  runtimeKind: "javascript" | "model-pack";
  modelPack?: {
    engine: string;
    state: ModelPackState;
    totalBytes: number;
    readyBytes: number;
    downloadedBytes?: number;
    downloadable: boolean;
    keepLoaded: boolean;
    residency?: ModelResidencyStatus;
  };
}

export interface PluginSnapshot {
  apiVersion: number;
  plugins: PluginSummary[];
  errors: { path: string; message: string }[];
}

/** 官方模型目录里的一项（`list_official_model_packs`）。 */
export interface OfficialModelPack {
  id: string;
  name: string;
  description: string;
  version: string;
  sizeBytes: number;
  notes?: string;
}

/** 官方插件目录里的一项（`list_official_provider_plugins`）。 */
export interface OfficialProviderPlugin {
  id: string;
  name: string;
  description: string;
  version: string;
  sizeBytes: number;
  capabilities: string[];
  allowedHosts: string[];
  notes?: string;
}

export function requiresExplicitTrust(error: unknown) {
  const reason = String(error);
  const lower = reason.toLowerCase();
  return (
    reason.includes("未签名")
    || reason.includes("尚未受信任")
    || lower.includes("unsigned")
    || lower.includes("not trusted")
    || lower.includes("untrusted")
  );
}

export async function refreshPluginConsumers() {
  await loadModelCatalog();
  hydrateModelOptions();
  await useProviderStore.getState().load();
  await useLiveInterpretStore.getState().refreshModels();
}

export async function installPluginPackage(
  sourcePath: string,
  options: { allowUnsigned: boolean; trustSigningKey: boolean; expectedArchiveStamp?: string },
) {
  const snapshot = await cmd<PluginSnapshot>(CMD.installProviderPlugin, {
    sourcePath,
    ...options,
  });
  await refreshPluginConsumers();
  return snapshot;
}
