import { LLM_PROVIDER_PRESETS } from "@/features/models/llmPresets";
import { gpuEnough, LOCAL_MODEL_NEEDS, type HardwareSummary } from "@/features/models/localModelNeeds";
import { acpSnapshotOf, providerReady, providerSecretFields } from "@/features/models/providerModels";
import { recommendedLlmModels } from "@/features/models/recommendedLlmModels";
import { ASR_API_KEY_URLS, providerApiKeyUrl } from "@/features/settings/apiKeyLinks";
import { shortcutBindingsQuery, type ShortcutBindingItem } from "@/features/hotkeys/catalog";
import type { ShortcutCombo } from "@/features/dictation/hotkeys";
import { setQueryData } from "@/hooks/useCachedQuery";
import { t } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import { saveAppSettings, useAppSettings } from "@/store/useAppSettingsStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import {
  useProviderStore,
  type AcpPresetStatus,
  type ProviderCapability,
  type ProviderProfile,
} from "@/store/useProviderStore";
import { normalizeAssistantPrefs } from "@/views/VoiceAssistantPanel";

/** 引导使用方式：离线模式（本地）、在线服务（第三方云端 API）或自由组合（双向搭配）。 */
export type UsageMode = "local" | "online" | "hybrid";
export type LocalPlanKey = "lite" | "full";
export type LocalAsrTier = "0.6b" | "1.7b";
export type OnlineBundleId = "bailian" | "volcengine" | "deepseek" | "llm-groq";
export type HybridDirection = "onlineAsrLocalPolish" | "localAsrOnlinePolish";
export type HybridLlmId = "deepseek" | "bailian" | "volcengine" | "kimi";
export type AssistantModelSource = "agent" | "cloud";
export type AssistantAgentPresetId = "antigravity" | "codex" | "claude";
export type AssistantCloudId = "bailian" | "deepseek" | "bigmodel" | "gemini";
export type AssistantAgentStateKind = "ready" | "detected" | "need_login" | "not_installed";

/** 本地润色模型包（单一常量，后续 1.7B 润色包上线时只需改此处与对应 provider ID）。 */
export const LOCAL_POLISH_PACK_ID = "official.llama-polish-4b";
export const LOCAL_POLISH_PROVIDER_ID = "local-polish-4b";
/** 与后端 `smart_text::LOCAL_POLISH_TEMPLATES` 一致。 */
export const LOCAL_POLISH_TEMPLATES = ["context-aware-polish", "polish"];

export const CUSTOM_DATA_SUBDIR = "SayItData";

export const LOCAL_LITE_ASR_MODEL = "local-funasr-nano-sentence-int8";
export const LOCAL_LITE_PACKS = [
  {
    id: "official.sherpa-funasr-nano-ctc",
    get name() { return t("onboarding.setup.pack.funasrNano"); },
    get fallbackSize() { return t("onboarding.setup.pack.funasrNanoSize"); },
  },
  {
    id: "official.sherpa-ct-punct-zh-en",
    get name() { return t("onboarding.setup.pack.ctPunct"); },
    get fallbackSize() { return t("onboarding.setup.pack.ctPunctSize"); },
  },
] as const;

export const LOCAL_FULL_ASR_TIERS = {
  "0.6b": {
    id: "official.transcribe-qwen3-asr-0.6b",
    get name() { return t("onboarding.setup.pack.qwen3Asr06b"); },
    get label() { return t("onboarding.setup.tier.06b"); },
    model: "local-qwen3-asr-0.6b-sentence-q5",
    get fallbackSize() { return t("onboarding.setup.pack.qwen3Asr06bSize"); },
  },
  "1.7b": {
    id: "official.transcribe-qwen3-asr-1.7b",
    get name() { return t("onboarding.setup.pack.qwen3Asr17b"); },
    get label() { return t("onboarding.setup.tier.17b"); },
    model: "local-qwen3-asr-1.7b-sentence-q5",
    get fallbackSize() { return t("onboarding.setup.pack.qwen3Asr17bSize"); },
  },
} as const;

export const LOCAL_POLISH_PACK_INFO = {
  id: LOCAL_POLISH_PACK_ID,
  get name() { return t("onboarding.setup.pack.localPolish"); },
  get fallbackSize() { return t("onboarding.setup.pack.localPolishSize"); },
} as const;

export interface LocalPackItem {
  id: string;
  name: string;
  fallbackSize: string;
}

export function localPlanPacks(plan: LocalPlanKey, asrTier: LocalAsrTier): LocalPackItem[] {
  if (plan === "lite") return [...LOCAL_LITE_PACKS];
  const asr = LOCAL_FULL_ASR_TIERS[asrTier];
  return [
    { id: asr.id, name: asr.name, fallbackSize: asr.fallbackSize },
    LOCAL_POLISH_PACK_INFO,
  ];
}

/** 本地润色是本地方案里最吃显卡的一环，按它判断这台电脑是否适合全能本地方案。 */
export function localPolishFits(hardware: HardwareSummary | undefined): boolean {
  return gpuEnough(hardware, LOCAL_MODEL_NEEDS[LOCAL_POLISH_PACK_ID].gpuMemoryMb!) === true;
}

/** 硬件检测已返回且明确不满足本地润色显存门槛（避免尚未检测到硬件时误禁用）。 */
export function localPolishDisallowed(hardware: HardwareSummary | undefined): boolean {
  return gpuEnough(hardware, LOCAL_MODEL_NEEDS[LOCAL_POLISH_PACK_ID].gpuMemoryMb!) === false;
}

export function localPolishVramHint(hardware: HardwareSummary | undefined): string {
  const minGb = Math.round((LOCAL_MODEL_NEEDS[LOCAL_POLISH_PACK_ID].gpuMemoryMb ?? 6144) / 1024);
  if (hardware?.unifiedMemory) {
    return t("onboarding.setup.vramHint.unified", { minGb });
  }
  return t("onboarding.setup.vramHint.discrete", { minGb });
}

/**
 * 与后端 `data_root::resolve_custom_target_dir` 一致的目录预览：
 * - 选默认目录本身时不套子文件夹；
 * - 路径末尾已是 `SayItData`（忽略大小写）时不重复嵌套；
 * - 其余目录（含 `D:\`、`E:\`、`/` 等磁盘根目录）自动追加 `SayItData`。
 */
export function resolveDataDirPreview(
  selected: string,
  defaultRoot: string,
  isMac = false,
): string {
  const trimmed = selected.trim();
  const normalizedDefault = defaultRoot.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return defaultRoot;

  // 根路径（如 D:\ 或 /）去掉末尾斜杠后只剩盘符或空串，特殊处理。
  const isWinDriveRoot = /^[a-zA-Z]:[\\/]+$/.test(trimmed);
  const isUnixRoot = /^\/+$/.test(trimmed);
  if (isWinDriveRoot) {
    return `${trimmed.slice(0, 2)}\\${CUSTOM_DATA_SUBDIR}`;
  }
  if (isUnixRoot) {
    return `/${CUSTOM_DATA_SUBDIR}`;
  }

  const clean = trimmed.replace(/[\\/]+$/, "");
  if (normalizedDefault && clean.toLowerCase() === normalizedDefault.toLowerCase()) {
    return defaultRoot;
  }
  if (new RegExp(`[\\\\/]${CUSTOM_DATA_SUBDIR}$`, "i").test(clean)) {
    return clean;
  }
  const sep = isMac || (clean.includes("/") && !clean.includes("\\")) ? "/" : "\\";
  return `${clean}${sep}${CUSTOM_DATA_SUBDIR}`;
}

export interface OnlineBundleKeySpec {
  capability: ProviderCapability;
  field: string;
  label: string;
  placeholder: string;
}

export interface OnlineBundle {
  id: OnlineBundleId;
  providerId: string;
  kind: string;
  name: string;
  tag: string;
  accent?: boolean;
  line: string;
  asrModel: string;
  keys: readonly OnlineBundleKeySpec[];
}

export interface HybridLlmOption {
  id: HybridLlmId;
  providerId: string;
  kind: string;
  name: string;
  tag: string;
  accent?: boolean;
  line: string;
  key: OnlineBundleKeySpec;
}

/** 引导里内置的 4 个「语音识别 + 大模型润色」一站式在线服务商。 */
export const ONLINE_BUNDLES: readonly OnlineBundle[] = [
  {
    id: "bailian",
    providerId: "bailian",
    kind: "sdk:bailian",
    get name() { return t("onboarding.setup.provider.bailian"); },
    get tag() { return t("onboarding.setup.online.bailian.tag"); },
    accent: true,
    get line() { return t("onboarding.setup.online.bailian.line"); },
    asrModel: "qwen-audio-3.1-asr-flash-streaming",
    keys: [
      {
        capability: "asr",
        field: "apiKey",
        get label() { return t("onboarding.setup.key.bailian"); },
        placeholder: "sk-...",
      },
    ],
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    get name() { return t("onboarding.setup.provider.volcengine"); },
    get tag() { return t("onboarding.setup.online.volcengine.tag"); },
    get line() { return t("onboarding.setup.online.volcengine.line"); },
    asrModel: "seed-asr-realtime-2.0",
    keys: [
      {
        capability: "asr",
        field: "apiKey",
        get label() { return t("onboarding.setup.key.volcAsr"); },
        get placeholder() { return t("onboarding.setup.key.volcAsrPlaceholder"); },
      },
      {
        capability: "llm",
        field: "arkApiKey",
        get label() { return t("onboarding.setup.key.volcArk"); },
        get placeholder() { return t("onboarding.setup.key.volcArkPlaceholder"); },
      },
    ],
  },
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    get tag() { return t("onboarding.setup.online.deepseek.tag"); },
    get line() { return t("onboarding.setup.online.deepseek.line"); },
    asrModel: "deepseek-asr",
    keys: [
      { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
    ],
  },
  {
    id: "llm-groq",
    providerId: "llm-groq",
    kind: "llm:groq",
    name: "Groq",
    get tag() { return t("onboarding.setup.online.groq.tag"); },
    get line() { return t("onboarding.setup.online.groq.line"); },
    asrModel: "whisper-large-v3-turbo",
    keys: [
      { capability: "asr", field: "apiKey", label: "Groq API Key", placeholder: "gsk_..." },
    ],
  },
];

export interface HybridAsrOption {
  id: OnlineBundleId;
  providerId: string;
  kind: string;
  name: string;
  tag: string;
  accent?: boolean;
  line: string;
  asrModel: string;
  key: OnlineBundleKeySpec;
}

/** 自由组合（在线语音识别 + 本地 AI 润色）可选的云端语音识别服务商，均仅需 1 把密钥。 */
export const HYBRID_ASR_OPTIONS: readonly HybridAsrOption[] = [
  {
    id: "bailian",
    providerId: "bailian",
    kind: "sdk:bailian",
    get name() { return t("onboarding.setup.provider.bailian"); },
    get tag() { return t("onboarding.setup.hybridAsr.bailian.tag"); },
    accent: true,
    get line() { return t("onboarding.setup.hybridAsr.bailian.line"); },
    asrModel: "qwen-audio-3.1-asr-flash-streaming",
    key: {
      capability: "asr",
      field: "apiKey",
      get label() { return t("onboarding.setup.key.bailian"); },
      placeholder: "sk-...",
    },
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    get name() { return t("onboarding.setup.provider.volcengine"); },
    get tag() { return t("onboarding.setup.hybridAsr.volcengine.tag"); },
    get line() { return t("onboarding.setup.hybridAsr.volcengine.line"); },
    asrModel: "seed-asr-realtime-2.0",
    key: {
      capability: "asr",
      field: "apiKey",
      get label() { return t("onboarding.setup.key.volcAsr"); },
      get placeholder() { return t("onboarding.setup.key.volcAsrPlaceholder"); },
    },
  },
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    get tag() { return t("onboarding.setup.hybridAsr.deepseek.tag"); },
    get line() { return t("onboarding.setup.hybridAsr.deepseek.line"); },
    asrModel: "deepseek-asr",
    key: { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
  },
  {
    id: "llm-groq",
    providerId: "llm-groq",
    kind: "llm:groq",
    name: "Groq",
    get tag() { return t("onboarding.setup.hybridAsr.groq.tag"); },
    get line() { return t("onboarding.setup.hybridAsr.groq.line"); },
    asrModel: "whisper-large-v3-turbo",
    key: { capability: "asr", field: "apiKey", label: "Groq API Key", placeholder: "gsk_..." },
  },
];

/** 组合模式（本地免费语音识别 + 云端 AI 润色）可选的主流云端大模型。 */
export const HYBRID_LLM_OPTIONS: readonly HybridLlmOption[] = [
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    get tag() { return t("onboarding.setup.hybridLlm.deepseek.tag"); },
    accent: true,
    get line() { return t("onboarding.setup.hybridLlm.deepseek.line"); },
    key: { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
  },
  {
    id: "bailian",
    providerId: "bailian",
    kind: "sdk:bailian",
    get name() { return t("onboarding.setup.provider.bailian"); },
    get tag() { return t("onboarding.setup.hybridLlm.bailian.tag"); },
    get line() { return t("onboarding.setup.hybridLlm.bailian.line"); },
    key: {
      capability: "llm",
      field: "apiKey",
      get label() { return t("onboarding.setup.key.bailian"); },
      placeholder: "sk-...",
    },
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    get name() { return t("onboarding.setup.provider.volcengine"); },
    get tag() { return t("onboarding.setup.hybridLlm.volcengine.tag"); },
    get line() { return t("onboarding.setup.hybridLlm.volcengine.line"); },
    key: {
      capability: "llm",
      field: "arkApiKey",
      get label() { return t("onboarding.setup.key.volcArk"); },
      get placeholder() { return t("onboarding.setup.key.volcArkPlaceholder"); },
    },
  },
  {
    id: "kimi",
    providerId: "llm-kimi",
    kind: "llm:kimi",
    name: "Kimi",
    get tag() { return t("onboarding.setup.hybridLlm.kimi.tag"); },
    get line() { return t("onboarding.setup.hybridLlm.kimi.line"); },
    key: { capability: "llm", field: "apiKey", label: "Kimi API Key", placeholder: "sk-..." },
  },
];

function secretField(profile: ProviderProfile, capability: ProviderCapability) {
  return providerSecretFields(profile, capability)[0];
}

function secretFieldFor(profile: ProviderProfile, capability: ProviderCapability): string {
  return secretField(profile, capability)?.key ?? "apiKey";
}

export function findProviderForSpec(
  spec: { providerId: string; kind: string },
  profiles: ProviderProfile[],
): ProviderProfile | undefined {
  return profiles.find((item) => item.id === spec.providerId || item.kind === spec.kind);
}

export function apiKeyUrlForBundle(
  bundle: { providerId: string; kind: string },
  keySpec: OnlineBundleKeySpec,
  profile?: ProviderProfile,
): string | undefined {
  const index = keySpec.field === "apiKey" ? 0 : 1;
  if (profile) {
    return keySpec.field === "apiKey"
      ? ASR_API_KEY_URLS[profile.id] ?? providerApiKeyUrl(profile, keySpec.field, 0)
      : providerApiKeyUrl(profile, keySpec.field, index);
  }
  return keySpec.field === "apiKey"
    ? ASR_API_KEY_URLS[bundle.providerId] ?? providerApiKeyUrl({ id: bundle.providerId, kind: bundle.kind }, keySpec.field, 0)
    : providerApiKeyUrl({ id: bundle.providerId, kind: bundle.kind }, keySpec.field, index);
}

export function bundleAlreadyConfigured(bundle: OnlineBundle, profiles: ProviderProfile[]): boolean {
  const profile = findProviderForSpec(bundle, profiles);
  if (!profile) return false;
  return bundle.keys.every((spec) => providerReady(profile, spec.capability));
}

export function hybridAsrAlreadyConfigured(option: HybridAsrOption, profiles: ProviderProfile[]): boolean {
  const profile = findProviderForSpec(option, profiles);
  return Boolean(profile && providerReady(profile, option.key.capability));
}

export function hybridLlmAlreadyConfigured(option: HybridLlmOption, profiles: ProviderProfile[]): boolean {
  const profile = findProviderForSpec(option, profiles);
  return Boolean(profile && providerReady(profile, option.key.capability));
}

function defaultLlmModelForKind(kind: string, profile?: ProviderProfile): string {
  const existing = String(profile?.config?.model ?? "").trim();
  if (existing) return existing;
  return recommendedLlmModels(kind)[0]?.id ?? "";
}

async function ensureProviderSaved(
  spec: { providerId: string; kind: string; name: string },
  keys: readonly OnlineBundleKeySpec[],
  draftKeys: Record<string, string>,
): Promise<ProviderProfile> {
  const store = useProviderStore.getState();
  let profile = findProviderForSpec(spec, store.profiles);

  if (!profile) {
    if (!spec.kind.startsWith("llm:")) {
      throw new Error(t("onboarding.setup.error.providerNotFound", { name: spec.name }));
    }
    const adapter = spec.kind.slice("llm:".length);
    const preset = LLM_PROVIDER_PRESETS.find((item) => item.adapter === adapter);
    const model = defaultLlmModelForKind(spec.kind) || (preset && "model" in preset ? preset.model : "");
    const firstKey = keys[0] ? (draftKeys[keys[0].field] ?? "").trim() : "";
    profile = await store.addLlmProvider({
      adapter,
      displayName: preset?.name ?? spec.name,
      model,
      apiKey: firstKey,
      endpoint: "",
    });
    return profile;
  }

  const configPatch: Record<string, unknown> = {};
  for (const keySpec of keys) {
    const value = (draftKeys[keySpec.field] ?? "").trim();
    if (value) {
      const targetField = secretFieldFor(profile, keySpec.capability) || keySpec.field;
      configPatch[targetField] = value;
    }
  }
  const model = defaultLlmModelForKind(profile.kind, profile);
  if (model) configPatch.model = model;

  if (Object.keys(configPatch).length > 0) {
    await store.updateConfig(profile.id, configPatch);
  }
  return profile;
}

/** 一键应用本地方案：同时写入听写识别模型与智能整理/本地规则开关。 */
export async function applyLocalPlan(plan: LocalPlanKey, asrTier: LocalAsrTier) {
  const patch = useDictPrefs.getState().patch;
  if (plan === "lite") {
    await patch({
      asrModel: LOCAL_LITE_ASR_MODEL,
      smartProcessingEnabled: false,
      localRulesEnabled: true,
    });
    return;
  }
  const asr = LOCAL_FULL_ASR_TIERS[asrTier];
  const template = useDictPrefs.getState().prefs.smartTemplateId;
  await patch({
    asrModel: asr.model,
    smartProcessingEnabled: true,
    smartLlmProviderId: LOCAL_POLISH_PROVIDER_ID,
    smartLlmModel: "",
    ...(LOCAL_POLISH_TEMPLATES.includes(template) ? {} : { smartTemplateId: LOCAL_POLISH_TEMPLATES[0] }),
  });
}

/** 一键配齐在线一站式服务商：保存 1～2 把密钥、设置默认听写识别模型、配置默认润色大模型并开启智能整理。 */
export async function applyOnlineBundle(
  bundle: OnlineBundle,
  draftKeys: Record<string, string>,
) {
  const profile = await ensureProviderSaved(bundle, bundle.keys, draftKeys);
  const store = useProviderStore.getState();
  if (store.defaults.llm !== profile.id) {
    await store.setDefault("llm", profile.id);
  }
  await useDictPrefs.getState().patch({
    asrModel: bundle.asrModel,
    smartProcessingEnabled: true,
    smartLlmProviderId: "default",
    smartLlmModel: "",
  });
}

/** 一键配齐自由组合（在线语音识别 + 本地 AI 润色）。 */
export async function applyHybridOnlineAsrPlan(option: HybridAsrOption, draftKey: string) {
  await ensureProviderSaved(option, [option.key], { [option.key.field]: draftKey });
  const template = useDictPrefs.getState().prefs.smartTemplateId;
  await useDictPrefs.getState().patch({
    asrModel: option.asrModel,
    smartProcessingEnabled: true,
    smartLlmProviderId: LOCAL_POLISH_PROVIDER_ID,
    smartLlmModel: "",
    ...(LOCAL_POLISH_TEMPLATES.includes(template) ? {} : { smartTemplateId: LOCAL_POLISH_TEMPLATES[0] }),
  });
}

/** 一键配齐自由组合（本地免费语音识别 + 云端大模型润色）。 */
export async function applyHybridLocalAsrPlan(option: HybridLlmOption, draftKey: string) {
  const profile = await ensureProviderSaved(option, [option.key], { [option.key.field]: draftKey });
  const store = useProviderStore.getState();
  if (store.defaults.llm !== profile.id) {
    await store.setDefault("llm", profile.id);
  }
  await useDictPrefs.getState().patch({
    asrModel: LOCAL_LITE_ASR_MODEL,
    smartProcessingEnabled: true,
    smartLlmProviderId: "default",
    smartLlmModel: "",
  });
}

export interface AssistantAgentOption {
  id: AssistantAgentPresetId;
  name: string;
}

export const ASSISTANT_AGENT_OPTIONS: readonly AssistantAgentOption[] = [
  { id: "antigravity", name: "Antigravity" },
  { id: "codex", name: "Codex" },
  { id: "claude", name: "Claude Code" },
];

export interface AssistantCloudOption {
  id: AssistantCloudId;
  providerId: string;
  kind: string;
  name: string;
  model: string;
  modelLabel: string;
  key: OnlineBundleKeySpec;
}

/** 智能助手引导精选的云端大模型（均原生支持联网搜索与看屏视觉）。 */
export const ASSISTANT_CLOUD_OPTIONS: readonly AssistantCloudOption[] = [
  {
    id: "bailian",
    providerId: "bailian",
    kind: "sdk:bailian",
    get name() { return t("onboarding.setup.provider.bailian"); },
    model: "qwen4-max",
    modelLabel: "Qwen4-Max",
    key: {
      capability: "llm",
      field: "apiKey",
      get label() { return t("onboarding.setup.key.bailian"); },
      placeholder: "sk-...",
    },
  },
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    model: "deepseek-flash",
    modelLabel: "V4.1 Flash",
    key: { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
  },
  {
    id: "bigmodel",
    providerId: "llm-bigmodel",
    kind: "llm:bigmodel",
    get name() { return t("onboarding.setup.provider.bigmodel"); },
    model: "glm-5.4",
    modelLabel: "GLM-5.4",
    key: { capability: "llm", field: "apiKey", label: "BigModel API Key", placeholder: "sk-..." },
  },
  {
    id: "gemini",
    providerId: "llm-gemini",
    kind: "llm:gemini",
    name: "Gemini",
    model: "gemini-3.8-flash",
    modelLabel: "3.8 Flash",
    key: { capability: "llm", field: "apiKey", label: "Gemini API Key", placeholder: "AIza..." },
  },
];

export function findAcpProfileForPreset(
  presetId: AssistantAgentPresetId,
  profiles: ProviderProfile[],
): ProviderProfile | undefined {
  const targetKind = `acp:${presetId}`;
  const matches = profiles.filter((item) => item.kind === targetKind);
  return matches.find((item) => acpSnapshotOf(item)?.ready) ?? matches[0];
}

export function resolveAssistantAgentState(
  presetId: AssistantAgentPresetId,
  acpPresets: readonly AcpPresetStatus[],
  profiles: ProviderProfile[],
): {
  status: AssistantAgentStateKind;
  profile?: ProviderProfile;
  preset?: AcpPresetStatus;
} {
  const preset = acpPresets.find((item) => item.id === presetId);
  const profile = findAcpProfileForPreset(presetId, profiles);
  const snapshot = profile ? acpSnapshotOf(profile) : null;
  if (snapshot?.ready) {
    return { status: "ready", profile, preset };
  }
  if (snapshot?.authRequired) {
    return { status: "need_login", profile, preset };
  }
  if (preset?.detected) {
    return { status: "detected", profile, preset };
  }
  return { status: "not_installed", profile, preset };
}

export function assistantCloudAlreadyConfigured(
  option: AssistantCloudOption,
  profiles: ProviderProfile[],
): boolean {
  const profile = findProviderForSpec(option, profiles);
  return Boolean(profile && providerReady(profile, option.key.capability));
}

async function saveAssistantAskConfig(providerId: string, model: string) {
  const current = normalizeAssistantPrefs(useAppSettings.getState().settings?.assistantPrefs ?? {});
  await saveAppSettings("assistant", {
    ...current,
    ask: {
      ...current.ask,
      llmProviderId: providerId,
      llmModel: model,
    },
    autoFoldBubble: true,
    webSearchEnabled: true,
    screenVisionEnabled: true,
    screenVisionOnlineNoticeDismissed: true,
  } as unknown as Record<string, unknown>);
}

export async function applyAssistantAskShortcut(combo: ShortcutCombo) {
  if (!combo.keyCode) return;
  const items = await cmd<ShortcutBindingItem[]>(CMD.updateShortcutBinding, {
    target: { kind: "assistant", action: "ask" },
    binding: {
      keyCode: combo.keyCode,
      ctrl: combo.ctrl,
      shift: combo.shift,
      alt: combo.alt,
      meta: combo.meta,
      capsLock: Boolean(combo.capsLock),
      triggerMode: "toggle",
    },
  });
  if (Array.isArray(items)) {
    setQueryData(shortcutBindingsQuery, items);
  }
}

export async function applyAssistantCloudSetup(
  option: AssistantCloudOption,
  draftKey: string,
  shortcut: ShortcutCombo,
) {
  const profile = await ensureProviderSaved(option, [option.key], { [option.key.field]: draftKey });
  await saveAssistantAskConfig(profile.id, option.model);
  await applyAssistantAskShortcut(shortcut);
}

export type AssistantAgentApplyResult =
  | { ok: true; profile: ProviderProfile }
  | { ok: false; reason: "need_login"; profile: ProviderProfile }
  | { ok: false; reason: "error"; message: string; profile: ProviderProfile };

export async function applyAssistantAgentSetup(
  presetId: AssistantAgentPresetId,
  displayName: string,
  shortcut: ShortcutCombo,
): Promise<AssistantAgentApplyResult> {
  const store = useProviderStore.getState();
  let profile = findAcpProfileForPreset(presetId, store.profiles);
  if (!profile) {
    profile = await store.addAcpProvider({
      preset: presetId,
      displayName,
      keepLoaded: true,
    });
  } else if (!acpSnapshotOf(profile)?.ready) {
    profile = await store.probeAcpProvider(profile.id);
  }
  const snapshot = acpSnapshotOf(profile);
  if (snapshot?.authRequired) {
    return { ok: false, reason: "need_login", profile };
  }
  if (!snapshot?.ready) {
    return {
      ok: false,
      reason: "error",
      message: snapshot?.lastError || t("onboarding.assistant.agentConnectFailed", { name: displayName }),
      profile,
    };
  }
  await saveAssistantAskConfig(profile.id, "");
  await applyAssistantAskShortcut(shortcut);
  return { ok: true, profile };
}
