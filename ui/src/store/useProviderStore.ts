import { create } from "zustand";
import { hydrateModelOptions } from "@/features/asr/modelOptions";
import { loadModelCatalog } from "@/features/asr/modelRegistry";
import { t } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { CMD, cmd } from "@/lib/tauri";

export type ProviderCapability = "asr" | "llm" | "translation" | "customization" | "ocr" | "punctuation" | "polish";

export interface ProviderStatus {
  hasApiKey?: boolean;
  configured?: boolean;
  /** 已保存的密钥字段。 */
  configuredSecrets?: string[];
}

export interface ProviderConfigField {
  key: string;
  label: string;
  fieldType: string;
  secret: boolean;
  /** 这把密钥只解锁某一种能力（如火山引擎的语音与方舟大模型）；不填即全部能力。 */
  capability?: ProviderCapability;
}

export interface ProviderProfile {
  id: string;
  kind: string;
  displayName: string;
  authKind: string;
  capabilities: ProviderCapability[];
  enabled: boolean;
  keepLoaded?: boolean;
  isDefaultAsr?: boolean;
  effectiveCapabilities?: ProviderCapability[];
  configFields?: ProviderConfigField[];
  actions?: string[];
  status?: ProviderStatus;
  config?: Record<string, unknown>;
}

export interface ProviderDefaults {
  asr: string;
  // 智能优化与智能助手默认使用的 LLM 供应商，空串表示未设置。
  llm: string;
  translation: string;
  ocr: string;
}

export interface ProviderResponse {
  profiles?: ProviderProfile[];
  defaults?: ProviderDefaults;
}

export type LlmReasoningEffort = "zero" | "low" | "high" | (string & {});
export type LlmModelSource = "remote" | "manual";
export type LlmModelAvailability = "available" | "missing" | "unknown";

export interface AcpPresetStatus {
  id: string;
  name: string;
  detected: boolean;
  runtimeLabel: string;
  missingHint: string;
  needsNode: boolean;
  complianceWarning: boolean;
  complianceNote: string;
}

export interface AcpConfigOptionChoice {
  value: string;
  label: string;
}

export interface AcpModelReasoningMeta {
  configId?: string | null;
  defaultValue?: string | null;
  options: AcpConfigOptionChoice[];
}

export interface AcpAgentSnapshot {
  agentName: string;
  agentTitle: string;
  agentVersion: string;
  supportsImage: boolean;
  supportsSystemPromptAppend: boolean;
  supportsSystemPromptOverride: boolean;
  supportsClose: boolean;
  authMethods: string[];
  authRequired: boolean;
  authHint: string;
  detectedRuntime: string;
  ready: boolean;
  lastError: string;
  modelConfigId?: string | null;
  reasoningConfigId?: string | null;
  modeConfigId?: string | null;
  availableReasoningValues: string[];
  availableModes: string[];
  modelReasoning: Record<string, AcpModelReasoningMeta>;
}

export interface LlmModelConfig {
  name: string;
  source: LlmModelSource;
  availability: LlmModelAvailability;
  reasoningEffort: LlmReasoningEffort;
  temperature: number | null;
  maxTokens: number | null;
}

interface ProviderState {
  profiles: ProviderProfile[];
  defaults: ProviderDefaults;
  overrides: Partial<Record<ProviderCapability, string>>;
  statusText: string;
  statusTone: "" | "ok" | "err";
  hydrateCatalog: (response: unknown) => void;

  load: () => Promise<void>;
  setDefault: (capability: ProviderCapability, providerId: string) => Promise<void>;
  updateConfig: (providerId: string, config: Record<string, unknown>) => Promise<ProviderProfile>;
  renameProvider: (providerId: string, displayName: string) => Promise<ProviderProfile>;
  addLlmProvider: (request: {
    adapter: string;
    displayName: string;
    model: string;
    apiKey: string;
    endpoint: string;
  }) => Promise<ProviderProfile>;
  detectAcpPresets: () => Promise<AcpPresetStatus[]>;
  addAcpProvider: (request: {
    preset: string;
    displayName?: string;
    command?: string;
    args?: string[];
    keepLoaded?: boolean;
  }) => Promise<ProviderProfile>;
  probeAcpProvider: (providerId: string) => Promise<ProviderProfile>;
  launchAcpLogin: (providerId: string) => Promise<string>;
  setKeepLoaded: (providerId: string, keepLoaded: boolean) => Promise<ProviderProfile>;
  refreshLlmModels: (providerId: string) => Promise<ProviderProfile>;
  removeLlmProvider: (providerId: string) => Promise<void>;
  setOverride: (capability: ProviderCapability, providerId: string) => void;
  effective: (capability: ProviderCapability) => string;
  optionsFor: (capability: ProviderCapability) => ProviderProfile[];
  labelFor: (providerId: string) => string;
}

const FALLBACK_DEFAULTS: ProviderDefaults = {
  asr: "",
  llm: "",
  translation: "",
  ocr: "",
};

function normalize(response: ProviderResponse): Pick<ProviderState, "profiles" | "defaults"> {
  return {
    profiles: response.profiles || [],
    defaults: { ...FALLBACK_DEFAULTS, ...(response.defaults || {}) },
  };
}

export const useProviderStore = create<ProviderState>((set, get) => ({
  profiles: [],
  defaults: FALLBACK_DEFAULTS,
  overrides: {},
  statusText: "",
  statusTone: "",
  hydrateCatalog: (response) => set(normalize(response as ProviderResponse)),

  load: async () => {
    try {
      const response = await cmd<ProviderResponse>(CMD.listProviders);
      const next = normalize(response);
      set({ ...next, statusText: t("models.providerStore.synced"), statusTone: "ok" });
    } catch (error) {
      set({ statusText: t("models.providerStore.loadFailed", { reason: String(error) }), statusTone: "err" });
    }
  },

  setDefault: async (capability, providerId) => {
    const response = await cmd<ProviderResponse>(CMD.setDefaultProvider, {
      request: { capability, providerId },
    });
    set({ ...normalize(response), statusText: t("models.providerStore.defaultUpdated"), statusTone: "ok" });
  },

  updateConfig: async (providerId, config) => {
    const response = await cmd<ProviderResponse>(CMD.updateProviderConfig, {
      providerId,
      config,
    });
    set({ ...normalize(response), statusText: t("models.providerStore.saved"), statusTone: "ok" });
    const profile = response.profiles?.find((item) => item.id === providerId);
    if (!profile) throw new Error(t("models.providerStore.notFoundWithId", { id: providerId }));
    return profile;
  },

  addLlmProvider: async (request) => {
    const existingIds = new Set(get().profiles.map((profile) => profile.id));
    const response = await cmd<ProviderResponse>(CMD.addLlmProvider, { request });
    set({ ...normalize(response), statusText: t("models.providerStore.llmAdded"), statusTone: "ok" });
    // 可添加大模型供应商（如 DeepSeek / MiMo / 智谱 / Gemini）同时挂载官方语音识别模型，新增后需同步刷新目录。
    await loadModelCatalog().then(() => hydrateModelOptions()).catch((error) => {
      console.warn("刷新模型目录失败", error);
    });
    const profile = response.profiles?.find((item) => !existingIds.has(item.id));
    if (!profile) throw new Error(t("models.providerStore.llmAddedNotFound"));
    return profile;
  },

  detectAcpPresets: async () => cmd<AcpPresetStatus[]>(CMD.detectAcpPresets),

  addAcpProvider: async (request) => {
    const existingIds = new Set(get().profiles.map((profile) => profile.id));
    const response = await cmd<ProviderResponse>(CMD.addAcpProvider, { request });
    set({ ...normalize(response), statusText: t("models.providerStore.llmAdded"), statusTone: "ok" });
    const profile = response.profiles?.find((item) => !existingIds.has(item.id));
    if (!profile) throw new Error(t("models.providerStore.llmAddedNotFound"));
    return profile;
  },

  probeAcpProvider: async (providerId) => {
    const response = await cmd<ProviderResponse>(CMD.probeAcpProvider, { providerId });
    set({ ...normalize(response), statusText: t("models.providerStore.synced"), statusTone: "ok" });
    const profile = response.profiles?.find((item) => item.id === providerId);
    if (!profile) throw new Error(t("models.providerStore.notFoundWithId", { id: providerId }));
    return profile;
  },

  launchAcpLogin: async (providerId) => cmd<string>(CMD.launchAcpLogin, { providerId }),

  setKeepLoaded: async (providerId, keepLoaded) => {
    const response = await cmd<ProviderResponse>(CMD.setProviderKeepLoaded, { providerId, keepLoaded });
    set({ ...normalize(response), statusText: t("models.providerStore.saved"), statusTone: "ok" });
    const profile = response.profiles?.find((item) => item.id === providerId);
    if (!profile) throw new Error(t("models.providerStore.notFoundWithId", { id: providerId }));
    return profile;
  },

  renameProvider: async (providerId, displayName) => {
    const response = await cmd<ProviderResponse>(CMD.renameProvider, { providerId, displayName });
    set({ ...normalize(response), statusText: t("models.providerStore.saved"), statusTone: "ok" });
    const profile = response.profiles?.find((item) => item.id === providerId);
    if (!profile) throw new Error(t("models.providerStore.notFoundWithId", { id: providerId }));
    return profile;
  },

  refreshLlmModels: async (providerId) => {
    try {
      const response = await cmd<ProviderResponse>(CMD.refreshLlmModels, { providerId });
      set({ ...normalize(response), statusText: t("models.providerStore.modelsUpdated"), statusTone: "ok" });
      const profile = response.profiles?.find((item) => item.id === providerId);
      if (!profile) throw new Error(t("models.providerStore.notFoundWithId", { id: providerId }));
      return profile;
    } catch (error) {
      const response = await cmd<ProviderResponse>(CMD.listProviders);
      set({ ...normalize(response), statusText: t("models.providerStore.modelsUpdateFailed", { reason: String(error) }), statusTone: "err" });
      throw error;
    }
  },

  removeLlmProvider: async (providerId) => {
    const response = await cmd<ProviderResponse>(CMD.removeLlmProvider, { providerId });
    set({ ...normalize(response), statusText: t("models.providerStore.llmRemoved"), statusTone: "ok" });
    await loadModelCatalog().then(() => hydrateModelOptions()).catch((error) => {
      console.warn("刷新模型目录失败", error);
    });
  },

  setOverride: (capability, providerId) => {
    set((state) => {
      const overrides = { ...state.overrides };
      if (!providerId || providerId === "default") delete overrides[capability];
      else overrides[capability] = providerId;
      return { overrides };
    });
  },

  effective: (capability) =>
    get().overrides[capability] ||
    get()
      .profiles.find((profile) => profile.effectiveCapabilities?.includes(capability))
      ?.id ||
    "",

  optionsFor: (capability) =>
    get().profiles.filter((profile) => profile.enabled && profile.capabilities.includes(capability)),

  labelFor: (providerId) => {
    const profile = get().profiles.find((item) => item.id === providerId);
    return profile ? localizeProviderName(profile.id, profile.displayName) : localizeProviderName(providerId, providerId);
  },
}));
