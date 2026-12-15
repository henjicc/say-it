import type { AcpAgentSnapshot, ProviderCapability, ProviderProfile } from "@/store/useProviderStore";

/** 按 shell 习惯拆分命令行参数，保留单/双引号内含空格的参数。 */
export function parseCliArgs(raw: string): string[] {
  const args: string[] = [];
  let current = "";
  let quote: '"' | "'" | null = null;
  for (const ch of raw) {
    if (quote) {
      if (ch === quote) quote = null;
      else current += ch;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (/\s/.test(ch)) {
      if (current) {
        args.push(current);
        current = "";
      }
    } else {
      current += ch;
    }
  }
  if (current) args.push(current);
  return args;
}

export function formatCliArgs(args: unknown): string {
  if (!Array.isArray(args)) return "";
  return args
    .map((item) => String(item))
    .filter(Boolean)
    .map((item) => (/\s/.test(item) ? `"${item.replace(/"/g, '\\"')}"` : item))
    .join(" ");
}

/** 是否为通过 ACP 协议接入的本地 Agent 供应商。 */
export function isAcpProvider(profile: ProviderProfile | undefined | null): boolean {
  return Boolean(profile?.kind?.startsWith("acp:"));
}

export function acpSnapshotOf(profile: ProviderProfile | undefined | null): AcpAgentSnapshot | null {
  const raw = profile?.config?.acpSnapshot;
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  const strList = (val: unknown) => (Array.isArray(val) ? val.filter((v): v is string => typeof v === "string") : []);
  return {
    agentName: typeof obj.agentName === "string" ? obj.agentName : "",
    agentTitle: typeof obj.agentTitle === "string" ? obj.agentTitle : "",
    agentVersion: typeof obj.agentVersion === "string" ? obj.agentVersion : "",
    supportsImage: typeof obj.supportsImage === "boolean" ? obj.supportsImage : true,
    supportsSystemPromptAppend: Boolean(obj.supportsSystemPromptAppend),
    supportsSystemPromptOverride: Boolean(obj.supportsSystemPromptOverride),
    supportsClose: Boolean(obj.supportsClose),
    authMethods: strList(obj.authMethods),
    authRequired: Boolean(obj.authRequired),
    authHint: typeof obj.authHint === "string" ? obj.authHint : "",
    detectedRuntime: typeof obj.detectedRuntime === "string" ? obj.detectedRuntime : "",
    ready: Boolean(obj.ready),
    lastError: typeof obj.lastError === "string" ? obj.lastError : "",
    modelConfigId: typeof obj.modelConfigId === "string" ? obj.modelConfigId : null,
    reasoningConfigId: typeof obj.reasoningConfigId === "string" ? obj.reasoningConfigId : null,
    modeConfigId: typeof obj.modeConfigId === "string" ? obj.modeConfigId : null,
    availableReasoningValues: strList(obj.availableReasoningValues),
    availableModes: strList(obj.availableModes),
  };
}

/** 需要填写密钥或设置的供应商才在模型页单独列出；内置 OCR、本机识别、或复用内置密钥的官方扩展插件不重复列出。 */
export function isManagedProvider(profile: ProviderProfile): boolean {
  if (!profile.enabled) return false;
  if (profile.authKind === "shared-builtin") return false;
  return profile.authKind !== "none" || Boolean(profile.configFields?.length);
}

export function providerSecretFields(profile: ProviderProfile, capability: ProviderCapability) {
  const fields = (profile.configFields ?? []).filter((field) => field.secret);
  const scoped = fields.filter((field) => field.capability === capability);
  return scoped.length ? scoped : fields.filter((field) => !field.capability);
}

/**
 * 供应商能否用。给了 `capability` 且有专管这种能力的密钥（如火山引擎的方舟密钥只管大模型）时，
 * 看这几把密钥是否已填；否则任一密钥填了就算可用。
 */
export function providerReady(profile: ProviderProfile, capability?: ProviderCapability): boolean {
  if (profile.authKind === "none") return true;
  if (capability && profile.configFields?.some((field) => field.secret && field.capability)) {
    const fields = providerSecretFields(profile, capability);
    if (fields.length) return fields.some((field) => profile.status?.configuredSecrets?.includes(field.key));
  }
  return Boolean(profile.status?.configured || profile.status?.hasApiKey);
}

function visibilityOf(profile: ProviderProfile): Record<string, boolean> {
  const value = profile.config?.modelVisibility;
  return value && typeof value === "object" ? value as Record<string, boolean> : {};
}

/** 模型是否出现在用途下拉框里；用户没有设过时按 shownByDefault。 */
export function isModelVisible(profile: ProviderProfile, modelId: string, shownByDefault: boolean): boolean {
  const stored = visibilityOf(profile)[modelId];
  return typeof stored === "boolean" ? stored : shownByDefault;
}

export function modelVisibilityPatch(profile: ProviderProfile, modelId: string, visible: boolean) {
  return { modelVisibility: { ...visibilityOf(profile), [modelId]: visible } };
}

/** 用途下拉框能否列出该模型：供应商无需配置（本机、插件模型包）时总能列出。 */
export function isModelOffered(
  profile: ProviderProfile | undefined,
  modelId: string,
  shownByDefault: boolean,
  capability?: ProviderCapability,
): boolean {
  if (!profile || !isManagedProvider(profile)) return true;
  return providerReady(profile, capability) && isModelVisible(profile, modelId, shownByDefault);
}
