import type { ProviderCapability, ProviderProfile } from "@/store/useProviderStore";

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
