import { create } from "zustand";
import { CMD, cmd } from "@/lib/tauri";
import {
  applyRulesPure,
  normalizeFuzzyFindKey,
  parseFindRulesFromText,
  parseRegexRulesFromText,
  serializeFindRulesToText,
  serializeRegexRulesToText,
  type ApplyRulesOptions,
  type LocalRule,
} from "@/features/dictation/localRulesEngine";

export type SubtitleFilterMaskMode = "stars" | "custom";

export interface SubtitleFilterConfig {
  enabled: boolean;
  filterOriginal: boolean;
  filterTranslation: boolean;
  maskMode: SubtitleFilterMaskMode;
  customMask: string;
  holdbackEnabled: boolean;
  rules: LocalRule[];
}

export function defaultSubtitleFilterConfig(): SubtitleFilterConfig {
  return {
    enabled: false,
    filterOriginal: true,
    filterTranslation: true,
    maskMode: "stars",
    customMask: "[已屏蔽]",
    holdbackEnabled: true,
    rules: [],
  };
}

function normalizeRule(raw: unknown, idx: number): LocalRule | null {
  if (!raw || typeof raw !== "object") return null;
  const item = raw as Partial<LocalRule> & { term?: unknown };
  const findVal = typeof item.find === "string"
    ? item.find
    : typeof item.term === "string"
      ? item.term
      : "";
  const patternVal = typeof item.pattern === "string" ? item.pattern : "";
  const isFind = item.mode === "find" || (!item.mode && Boolean(findVal) && !patternVal);
  const aliases = Array.isArray(item.aliases)
    ? item.aliases.filter((a): a is string => typeof a === "string").map((a) => a.trim()).filter(Boolean)
    : [];
  const blacklist = Array.isArray(item.blacklist)
    ? item.blacklist.filter((b): b is string => typeof b === "string").map((b) => b.trim()).filter(Boolean)
    : [];
  const id = typeof item.id === "string" && item.id.trim()
    ? item.id.trim()
    : `sf-${idx}-${crypto.randomUUID()}`;
  return {
    id,
    enabled: item.enabled !== false,
    name: typeof item.name === "string" ? item.name : "",
    mode: isFind ? "find" : "regex",
    find: isFind ? findVal : "",
    pattern: isFind ? "" : patternVal,
    flags: typeof item.flags === "string"
      ? (isFind && !item.flags.trim() ? "gi" : item.flags)
      : (isFind ? "gi" : "g"),
    replacement: typeof item.replacement === "string" ? item.replacement : "",
    ...(aliases.length > 0 ? { aliases } : {}),
    ...(blacklist.length > 0 ? { blacklist } : {}),
  };
}

function normalizeConfig(raw: Partial<SubtitleFilterConfig> | null | undefined): SubtitleFilterConfig {
  const base = defaultSubtitleFilterConfig();
  if (!raw || typeof raw !== "object") return base;
  const rawRules: unknown[] = Array.isArray(raw.rules) ? raw.rules : [];
  const rules = rawRules
    .map((item, idx) => normalizeRule(item, idx))
    .filter((item): item is LocalRule => item !== null);
  return {
    enabled: raw.enabled === true,
    filterOriginal: raw.filterOriginal !== false,
    filterTranslation: raw.filterTranslation !== false,
    maskMode: raw.maskMode === "custom" ? "custom" : "stars",
    customMask: typeof raw.customMask === "string" && raw.customMask.trim() ? raw.customMask.trim() : base.customMask,
    holdbackEnabled: raw.holdbackEnabled !== false,
    rules,
  };
}

/** 将字幕过滤规则序列化为纯文本（同时包含查找替换与正则表达式，支持直接导出/再导入）。 */
export function serializeSubtitleFilterText(rules: LocalRule[]): string {
  const findText = serializeFindRulesToText(rules);
  const regexText = serializeRegexRulesToText(rules);
  return [findText, regexText].filter(Boolean).join("\n\n");
}

/** 导入 `.json` 或 `.txt` 规则文件，兼容数组、完整配置对象、查找替换文本与 `/regex/flags => ...` 正则文本。 */
export function parseImportedFilterFile(
  content: string,
  fileName: string,
  locale: "zh-Hans" | "zh-Hant" | "en" = "zh-Hans",
): LocalRule[] {
  const trimmed = content.trim();
  if (!trimmed) return [];
  if (/\.json$/i.test(fileName) || trimmed.startsWith("{") || trimmed.startsWith("[")) {
    try {
      const parsed = JSON.parse(trimmed) as unknown;
      const rawList = Array.isArray(parsed)
        ? parsed
        : parsed && typeof parsed === "object" && Array.isArray((parsed as { rules?: unknown }).rules)
          ? (parsed as { rules: unknown[] }).rules
          : null;
      if (rawList) {
        return normalizeConfig({ rules: rawList as LocalRule[] }).rules.filter(
          (r) => (r.mode === "find" ? Boolean(normalizeFuzzyFindKey(r.find ?? "")) : Boolean(r.pattern)),
        );
      }
    } catch {
      /* 回退到纯文本行解析 */
    }
  }

  const regexLines: string[] = [];
  const findLines: string[] = [];
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#") || line.startsWith("//")) continue;
    if (/^\/.+\/[gims]*\s*=>/.test(line)) {
      regexLines.push(line);
    } else {
      findLines.push(line);
    }
  }
  const importedRegex = regexLines.length > 0
    ? parseRegexRulesFromText(regexLines.join("\n"), locale).rules.map((r) => ({ ...r, mode: "regex" as const }))
    : [];
  const importedFind = findLines.length > 0
    ? parseFindRulesFromText(findLines.join("\n"), { allowBareTerm: true }).filter((r) =>
        Boolean(normalizeFuzzyFindKey(r.find ?? "")),
      )
    : [];
  return [...importedRegex, ...importedFind];
}

export function buildSubtitleFilterPreviewOptions(config: SubtitleFilterConfig): ApplyRulesOptions {
  return {
    trim: false,
    fuzzyFind: true,
    defaultFindMask: {
      mode: config.maskMode,
      customMask: config.customMask,
    },
  };
}

/** 前端舞台预览（共用 `localRulesEngine.ts` 的 `applyRulesPure`；实际输出过滤以 Rust 端为唯一权威）。 */
export function applySubtitleFilterPreview(
  text: string,
  config: SubtitleFilterConfig,
  kind: "original" | "translation",
): string {
  if (!text || !config.enabled || config.rules.length === 0) return text;
  if (kind === "original" && !config.filterOriginal) return text;
  if (kind === "translation" && !config.filterTranslation) return text;
  return applyRulesPure(text, config.rules, buildSubtitleFilterPreviewOptions(config));
}

export function mergeImportedSubtitleFilterRules(
  existing: LocalRule[],
  imported: LocalRule[],
): LocalRule[] {
  const next = existing.map((r) => ({ ...r }));
  for (const item of imported) {
    if (item.mode === "find") {
      const key = normalizeFuzzyFindKey(item.find ?? "");
      if (!key) continue;
      const idx = next.findIndex((r) => r.mode === "find" && normalizeFuzzyFindKey(r.find ?? "") === key);
      if (idx >= 0) {
        const prev = next[idx];
        const aliases = Array.from(new Set([...(prev.aliases ?? []), ...(item.aliases ?? [])]));
        const blacklist = Array.from(new Set([...(prev.blacklist ?? []), ...(item.blacklist ?? [])]));
        next[idx] = {
          ...prev,
          replacement: item.replacement || prev.replacement,
          flags: item.flags || prev.flags,
          enabled: item.enabled,
          ...(aliases.length > 0 ? { aliases } : {}),
          ...(blacklist.length > 0 ? { blacklist } : {}),
        };
      } else {
        next.push(item);
      }
    } else if (item.pattern) {
      const idx = next.findIndex(
        (r) => r.mode !== "find" && ((item.name && r.name === item.name) || r.pattern === item.pattern),
      );
      if (idx >= 0) {
        next[idx] = { ...next[idx], ...item, id: next[idx].id };
      } else {
        next.unshift(item);
      }
    }
  }
  return next;
}

interface SubtitleFilterState {
  config: SubtitleFilterConfig;
  loaded: boolean;
  saving: boolean;
  load: (force?: boolean) => Promise<void>;
  patch: (
    partial: Partial<SubtitleFilterConfig> | ((current: SubtitleFilterConfig) => Partial<SubtitleFilterConfig>),
  ) => Promise<SubtitleFilterConfig>;
}

let writeQueue: Promise<unknown> = Promise.resolve();
let latestSaveSeq = 0;
let lastConfirmedConfig: SubtitleFilterConfig | null = null;

function enqueueWrite<T>(task: () => Promise<T>): Promise<T> {
  const run = writeQueue.catch(() => undefined).then(task);
  writeQueue = run;
  return run;
}

export const useSubtitleFilterStore = create<SubtitleFilterState>((set, get) => ({
  config: defaultSubtitleFilterConfig(),
  loaded: false,
  saving: false,
  load: async (force = false) => {
    if (get().loaded && !force) return;
    const seqAtStart = latestSaveSeq;
    const remote = await cmd<SubtitleFilterConfig>(CMD.getSubtitleFilterConfig);
    const clean = normalizeConfig(remote);
    lastConfirmedConfig = clean;
    if (latestSaveSeq === seqAtStart) {
      set({ config: clean, loaded: true });
    }
  },
  patch: async (partialOrUpdater) => {
    const seq = ++latestSaveSeq;
    const isFn = typeof partialOrUpdater === "function";
    const needsFreshRead = !get().loaded || (!isFn && partialOrUpdater.rules === undefined);
    const optimisticBase = get().config;
    if (get().loaded) {
      const delta = isFn ? partialOrUpdater(optimisticBase) : partialOrUpdater;
      set({ config: normalizeConfig({ ...optimisticBase, ...delta }), saving: true });
    } else {
      set({ saving: true });
    }
    return enqueueWrite(async () => {
      let base = lastConfirmedConfig ?? optimisticBase;
      try {
        if (needsFreshRead) {
          const remote = await cmd<SubtitleFilterConfig>(CMD.getSubtitleFilterConfig);
          base = normalizeConfig(remote);
          lastConfirmedConfig = base;
        }
        const delta = isFn ? partialOrUpdater(base) : partialOrUpdater;
        const merged = normalizeConfig({ ...base, ...delta });
        const saved = await cmd<SubtitleFilterConfig>(CMD.saveSubtitleFilterConfig, { config: merged });
        const clean = normalizeConfig(saved);
        lastConfirmedConfig = clean;
        if (seq === latestSaveSeq) {
          set({ config: clean, loaded: true, saving: false });
        }
        return clean;
      } catch (error) {
        if (seq === latestSaveSeq) {
          set({ config: lastConfirmedConfig ?? optimisticBase, saving: false });
        }
        throw error;
      }
    });
  },
}));
