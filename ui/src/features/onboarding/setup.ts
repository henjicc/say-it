import { LLM_PROVIDER_PRESETS } from "@/features/models/llmPresets";
import { gpuEnough, LOCAL_MODEL_NEEDS, type HardwareSummary } from "@/features/models/localModelNeeds";
import { providerReady, providerSecretFields } from "@/features/models/providerModels";
import { recommendedLlmModels } from "@/features/models/recommendedLlmModels";
import { ASR_API_KEY_URLS, providerApiKeyUrl } from "@/features/settings/apiKeyLinks";
import { useDictPrefs } from "@/store/useDictPrefs";
import {
  useProviderStore,
  type ProviderCapability,
  type ProviderProfile,
} from "@/store/useProviderStore";

/** 引导使用方式：离线模式（本地）、在线服务（第三方云端 API）或自由组合（双向搭配）。 */
export type UsageMode = "local" | "online" | "hybrid";
export type LocalPlanKey = "lite" | "full";
export type LocalAsrTier = "0.6b" | "1.7b";
export type OnlineBundleId = "bailian" | "volcengine" | "deepseek" | "llm-groq";
export type HybridDirection = "onlineAsrLocalPolish" | "localAsrOnlinePolish";
export type HybridLlmId = "deepseek" | "bailian" | "volcengine" | "kimi";

/** 本地润色模型包（单一常量，后续 1.7B 润色包上线时只需改此处与对应 provider ID）。 */
export const LOCAL_POLISH_PACK_ID = "official.llama-polish-4b";
export const LOCAL_POLISH_PROVIDER_ID = "local-polish-4b";
/** 与后端 `smart_text::LOCAL_POLISH_TEMPLATES` 一致。 */
export const LOCAL_POLISH_TEMPLATES = ["context-aware-polish", "polish"];

export const CUSTOM_DATA_SUBDIR = "SayItData";

export const LOCAL_LITE_ASR_MODEL = "local-funasr-nano-sentence-int8";
export const LOCAL_LITE_PACKS = [
  { id: "official.sherpa-funasr-nano-ctc", name: "Fun-ASR-Nano 语音识别", fallbackSize: "约 550 MB" },
  { id: "official.sherpa-ct-punct-zh-en", name: "中英自动标点", fallbackSize: "约 100 MB" },
] as const;

export const LOCAL_FULL_ASR_TIERS = {
  "0.6b": {
    id: "official.transcribe-qwen3-asr-0.6b",
    name: "Qwen3-ASR-0.6B 听写",
    label: "0.6B 轻快",
    model: "local-qwen3-asr-0.6b-sentence-q5",
    fallbackSize: "约 620 MB",
  },
  "1.7b": {
    id: "official.transcribe-qwen3-asr-1.7b",
    name: "Qwen3-ASR-1.7B 听写",
    label: "1.7B 高准",
    model: "local-qwen3-asr-1.7b-sentence-q5",
    fallbackSize: "约 1.4 GB",
  },
} as const;

export const LOCAL_POLISH_PACK_INFO = {
  id: LOCAL_POLISH_PACK_ID,
  name: "SayIt-Polish 独家本地润色",
  fallbackSize: "约 2.6 GB",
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
    return `当前 Mac 可用显存偏小（建议至少 ${minGb} GB 统一内存余量），不推荐本地运行润色大模型；如需 AI 润色建议改用在线服务。`;
  }
  return `未检测到满足要求的独立显卡（建议至少 ${minGb} GB 显存），不推荐本地运行润色大模型；如需 AI 润色建议改用在线服务。`;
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
    name: "阿里云百炼",
    tag: "推荐 · 1 把密钥",
    accent: true,
    line: "实时边说边出字，识别润色一站搞定",
    asrModel: "qwen-audio-3.1-asr-flash-streaming",
    keys: [
      { capability: "asr", field: "apiKey", label: "百炼 API Key", placeholder: "sk-..." },
    ],
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    name: "火山引擎",
    tag: "2 把密钥",
    line: "豆包实时语音，配火山方舟大模型",
    asrModel: "seed-asr-realtime-2.0",
    keys: [
      { capability: "asr", field: "apiKey", label: "语音服务密钥", placeholder: "粘贴语音 API Key" },
      { capability: "llm", field: "arkApiKey", label: "方舟大模型 API Key", placeholder: "粘贴方舟 API Key" },
    ],
  },
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    tag: "1 把密钥",
    line: "支持语音识别、润色与助手联网搜索",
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
    tag: "免费额度",
    line: "Whisper 整句识别，配极速海外大模型",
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
    name: "阿里云百炼",
    tag: "推荐",
    accent: true,
    line: "实时边说边出字，国内直连稳定",
    asrModel: "qwen-audio-3.1-asr-flash-streaming",
    key: { capability: "asr", field: "apiKey", label: "百炼 API Key", placeholder: "sk-..." },
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    name: "火山引擎",
    tag: "中文极准",
    line: "豆包实时语音识别，只需语音密钥",
    asrModel: "seed-asr-realtime-2.0",
    key: { capability: "asr", field: "apiKey", label: "语音服务密钥", placeholder: "粘贴语音 API Key" },
  },
  {
    id: "deepseek",
    providerId: "llm-deepseek",
    kind: "llm:deepseek",
    name: "DeepSeek",
    tag: "1 把密钥",
    line: "短音频识别，同时可用助手联网能力",
    asrModel: "deepseek-asr",
    key: { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
  },
  {
    id: "llm-groq",
    providerId: "llm-groq",
    kind: "llm:groq",
    name: "Groq",
    tag: "免费额度",
    line: "Whisper 整句识别，响应极快",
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
    tag: "推荐",
    accent: true,
    line: "性价比高，支持润色与助手联网搜索",
    key: { capability: "llm", field: "apiKey", label: "DeepSeek API Key", placeholder: "sk-..." },
  },
  {
    id: "bailian",
    providerId: "bailian",
    kind: "sdk:bailian",
    name: "阿里云百炼",
    tag: "国内直连",
    line: "通义千问大模型，润色稳定响应快",
    key: { capability: "llm", field: "apiKey", label: "百炼 API Key", placeholder: "sk-..." },
  },
  {
    id: "volcengine",
    providerId: "volcengine",
    kind: "sdk:volcengine",
    name: "火山引擎",
    tag: "方舟大模型",
    line: "豆包大模型，支持润色与联网搜索",
    key: { capability: "llm", field: "arkApiKey", label: "方舟大模型 API Key", placeholder: "粘贴方舟 API Key" },
  },
  {
    id: "kimi",
    providerId: "llm-kimi",
    kind: "llm:kimi",
    name: "Kimi",
    tag: "长文润色",
    line: "月之暗面大模型，表达自然支持联网",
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
      throw new Error(`没有找到 ${spec.name} 供应商`);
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
