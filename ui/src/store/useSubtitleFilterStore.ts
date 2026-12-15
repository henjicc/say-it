import { create } from "zustand";
import { CMD, cmd } from "@/lib/tauri";

export type SubtitleFilterMaskMode = "stars" | "custom";

export interface SubtitleFilterRule {
  id: string;
  term: string;
  aliases: string[];
  replacement: string;
  enabled: boolean;
}

export interface SubtitleFilterConfig {
  enabled: boolean;
  filterOriginal: boolean;
  filterTranslation: boolean;
  maskMode: SubtitleFilterMaskMode;
  customMask: string;
  holdbackEnabled: boolean;
  rules: SubtitleFilterRule[];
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

function normalizeConfig(raw: Partial<SubtitleFilterConfig> | null | undefined): SubtitleFilterConfig {
  const base = defaultSubtitleFilterConfig();
  if (!raw || typeof raw !== "object") return base;
  const rawRules: unknown[] = Array.isArray(raw.rules) ? raw.rules : [];
  const rules: SubtitleFilterRule[] = rawRules
    .filter((item): item is Partial<SubtitleFilterRule> => Boolean(item && typeof item === "object"))
    .map((item, idx) => ({
      id: typeof item.id === "string" && item.id.trim() ? item.id.trim() : `sf-${idx}-${crypto.randomUUID()}`,
      term: typeof item.term === "string" ? item.term.trim() : "",
      aliases: Array.isArray(item.aliases)
        ? item.aliases
            .filter((a): a is string => typeof a === "string")
            .map((a) => a.trim())
            .filter(Boolean)
        : [],
      replacement: typeof item.replacement === "string" ? item.replacement.trim() : "",
      enabled: item.enabled !== false,
    }))
    .filter((item) => item.term.length > 0);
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

/**
 * 批量文本解析：每行一条，支持以下格式（空行与 `#` 注释行自动忽略）：
 * - `原词`
 * - `原词 => 替换文字`（亦兼容 `=`）
 * - `原词 | 别名1, 别名2`
 * - `原词 | 别名1, 别名2 => 替换文字`
 */
export function parseSubtitleFilterText(text: string): SubtitleFilterRule[] {
  const rules: SubtitleFilterRule[] = [];
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const arrowIndex = line.indexOf("=>");
    const eqIndex = arrowIndex >= 0 ? -1 : line.indexOf("=");
    const left = (
      arrowIndex >= 0
        ? line.slice(0, arrowIndex)
        : eqIndex >= 0
          ? line.slice(0, eqIndex)
          : line
    ).trim();
    const replacement = (
      arrowIndex >= 0
        ? line.slice(arrowIndex + 2)
        : eqIndex >= 0
          ? line.slice(eqIndex + 1)
          : ""
    ).trim();
    if (!left) continue;
    const pipeIndex = left.indexOf("|");
    const term = (pipeIndex >= 0 ? left.slice(0, pipeIndex) : left).trim();
    if (!term || !normalizeFilterTermKey(term)) continue;
    const aliases = pipeIndex >= 0
      ? left
          .slice(pipeIndex + 1)
          .split(/[,，、|]+/)
          .map((item) => item.trim())
          .filter((item) => Boolean(item && normalizeFilterTermKey(item)))
      : [];
    rules.push({
      id: `sf-${crypto.randomUUID()}`,
      term,
      aliases,
      replacement,
      enabled: true,
    });
  }
  return rules;
}

export function serializeSubtitleFilterText(rules: SubtitleFilterRule[]): string {
  return rules
    .map((rule) => {
      const left = rule.aliases.length > 0
        ? `${rule.term} | ${rule.aliases.join(", ")}`
        : rule.term;
      return rule.replacement ? `${left} => ${rule.replacement}` : left;
    })
    .join("\n");
}

/** 导入 `.json` 或 `.txt` 词表文件，兼容数组、完整配置对象及纯文本逐行词表。 */
export function parseImportedFilterFile(content: string, fileName: string): SubtitleFilterRule[] {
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
        return normalizeConfig({ rules: rawList as SubtitleFilterRule[] }).rules;
      }
    } catch {
      /* 回退到纯文本行解析 */
    }
  }
  return parseSubtitleFilterText(content);
}

function toHalfwidthChar(ch: string): string {
  const code = ch.charCodeAt(0);
  if (code === 0x3000) return " ";
  if (code >= 0xff01 && code <= 0xff5e) return String.fromCharCode(code - 0xfee0);
  return ch;
}

const SEP_RE = /[\s._\-·•・'’"`/\\*~|\u200B\u200C\u200D\uFEFF]/;
const ASCII_ALNUM_RE = /^[A-Za-z0-9]$/;

export function normalizeFilterTermKey(text: string): string {
  return normalizePreviewChars(text)
    .filter((item) => item.ch !== "\n")
    .map((item) => item.ch)
    .join("");
}

interface NormChar {
  ch: string;
  start: number;
  end: number;
}

function normalizePreviewChars(text: string): NormChar[] {
  const out: NormChar[] = [];
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i)!;
    const raw = String.fromCodePoint(cp);
    const next = i + raw.length;
    const hw = toHalfwidthChar(raw);
    if (hw === "\n" || hw === "\r") {
      out.push({ ch: "\n", start: i, end: next });
    } else if (!SEP_RE.test(hw)) {
      out.push({ ch: hw.toLowerCase(), start: i, end: next });
    }
    i = next;
  }
  return out;
}

/** 仅用于前端舞台预览的轻量过滤实现（实际字幕输出过滤以 Rust 后端 `word_filter.rs` 为唯一权威）。 */
export function applySubtitleFilterPreview(
  text: string,
  config: SubtitleFilterConfig,
  kind: "original" | "translation",
): string {
  if (!text || !config.enabled) return text;
  if (kind === "original" && !config.filterOriginal) return text;
  if (kind === "translation" && !config.filterTranslation) return text;
  const patterns = config.rules
    .filter((rule) => rule.enabled)
    .flatMap((rule) => [rule.term, ...rule.aliases].map((phrase) => ({
      chars: normalizePreviewChars(phrase).filter((c) => c.ch !== "\n").map((c) => c.ch),
      replacement: rule.replacement.trim(),
    })))
    .filter((p) => p.chars.length > 0)
    .sort((a, b) => b.chars.length - a.chars.length);
  if (patterns.length === 0) return text;

  const norm = normalizePreviewChars(text);
  let out = "";
  let cursor = 0;
  let i = 0;
  while (i < norm.length) {
    if (norm[i].ch === "\n") {
      i += 1;
      continue;
    }
    let hit: (typeof patterns)[number] | null = null;
    for (const p of patterns) {
      if (i + p.chars.length > norm.length) continue;
      const startAscii = ASCII_ALNUM_RE.test(p.chars[0]);
      if (startAscii && norm[i].start > 0) {
        const prev = toHalfwidthChar(text[norm[i].start - 1]);
        if (ASCII_ALNUM_RE.test(prev)) continue;
      }
      let ok = true;
      for (let k = 0; k < p.chars.length; k++) {
        if (norm[i + k].ch !== p.chars[k]) {
          ok = false;
          break;
        }
      }
      if (!ok) continue;
      const endPos = norm[i + p.chars.length - 1].end;
      const endAscii = ASCII_ALNUM_RE.test(p.chars[p.chars.length - 1]);
      if (endAscii && endPos < text.length) {
        const next = toHalfwidthChar(text[endPos]);
        if (ASCII_ALNUM_RE.test(next)) continue;
      }
      hit = p;
      break;
    }
    if (hit) {
      const startPos = norm[i].start;
      const endPos = norm[i + hit.chars.length - 1].end;
      out += text.slice(cursor, startPos);
      out += hit.replacement
        || (config.maskMode === "custom" ? config.customMask : "*".repeat(Math.max(3, Math.min(hit.chars.length, 6))));
      cursor = endPos;
      i += hit.chars.length;
    } else {
      i += 1;
    }
  }
  out += text.slice(cursor);
  return out;
}

interface SubtitleFilterState {
  config: SubtitleFilterConfig;
  loaded: boolean;
  saving: boolean;
  load: (force?: boolean) => Promise<void>;
  save: (next: SubtitleFilterConfig) => Promise<SubtitleFilterConfig>;
  patch: (partial: Partial<SubtitleFilterConfig>) => Promise<SubtitleFilterConfig>;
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
  save: async (next) => {
    const normalized = normalizeConfig(next);
    const seq = ++latestSaveSeq;
    const fallback = lastConfirmedConfig ?? get().config;
    set({ config: normalized, loaded: true, saving: true });
    return enqueueWrite(async () => {
      try {
        const saved = await cmd<SubtitleFilterConfig>(CMD.saveSubtitleFilterConfig, { config: normalized });
        const clean = normalizeConfig(saved);
        lastConfirmedConfig = clean;
        if (seq === latestSaveSeq) {
          set({ config: clean, loaded: true, saving: false });
        }
        return clean;
      } catch (error) {
        if (seq === latestSaveSeq) {
          set({ config: fallback, saving: false });
        }
        throw error;
      }
    });
  },
  patch: async (partial) => {
    const seq = ++latestSaveSeq;
    const needsFreshRead = !get().loaded || partial.rules === undefined;
    const optimisticBase = get().config;
    if (get().loaded) {
      set({ config: normalizeConfig({ ...optimisticBase, ...partial }), saving: true });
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
        const merged = normalizeConfig({ ...base, ...partial });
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
