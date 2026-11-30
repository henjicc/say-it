import {
  applyRulesPure,
  mergeLocalRules,
  type LocalRule,
} from "@/features/dictation/localRulesEngine";
import type { EditableCue } from "@/features/transcription/subtitles";

export type SubtitleLocalPresetId = "fillers" | "stutter" | "punctuation" | "custom-find";

export interface SubtitleLocalPreset {
  id: SubtitleLocalPresetId;
  label: string;
  description: string;
}

export const SUBTITLE_LOCAL_PRESETS: readonly SubtitleLocalPreset[] = [
  {
    id: "fillers",
    label: "去除语气词与口头禅",
    description: "清理嗯、呃、啊、哦、um/uh 与句首然后/就是说/那个",
  },
  {
    id: "stutter",
    label: "去除口吃重复",
    description: "合并连续重复词，如我我、这这个、然后然后",
  },
  {
    id: "punctuation",
    label: "标点与空格规整",
    description: "清句首残余标点、合并连续标点、中英自动加空格",
  },
  {
    id: "custom-find",
    label: "仅应用自定义替换",
    description: "只执行已启用的查找替换词表，不改动语气词",
  },
];

const PRESET_BUILTIN_IDS: Record<Exclude<SubtitleLocalPresetId, "custom-find">, readonly string[]> = {
  // 去掉语气词后同步清句首残余标点与多余空格，避免留下孤立逗号。
  fillers: [
    "fillers-core",
    "fillers-bound",
    "fillers-en",
    "fillers-soft",
    "start-strip-punct",
    "dedupe-punct",
    "trim-spaces",
  ],
  stutter: ["dedupe-stutter", "trim-spaces"],
  punctuation: [
    "start-strip-punct",
    "dedupe-punct",
    "punct-space",
    "trim-spaces",
    "cjk-latin-space",
  ],
};

/** 统计当前已启用且有效的自定义查找替换规则条数。 */
export function countEnabledCustomFindRules(userRules: readonly LocalRule[]): number {
  return userRules.filter(
    (rule) => rule.mode === "find" && rule.enabled && Boolean((rule.find ?? "").trim()),
  ).length;
}

/**
 * 为指定快捷预设构建本次运行的规则列表（不修改用户保存的规则开关）：
 * - 内置预设从合并后的规则表按预设顺序取对应规则，并临时置为启用（保留用户自定义的正则改动）；
 * - 自定义替换预设仅取用户已启用的查找替换规则。
 */
export function resolveSubtitlePresetRules(
  presetId: SubtitleLocalPresetId,
  userRules: readonly LocalRule[],
): LocalRule[] {
  if (presetId === "custom-find") {
    return userRules.filter(
      (rule) => rule.mode === "find" && rule.enabled && Boolean((rule.find ?? "").trim()),
    );
  }
  const merged = mergeLocalRules(userRules as LocalRule[]);
  const byId = new Map(merged.map((rule) => [rule.id, rule]));
  const ids = PRESET_BUILTIN_IDS[presetId];
  const selected: LocalRule[] = [];
  for (const id of ids) {
    const rule = byId.get(id);
    if (rule) selected.push({ ...rule, enabled: true });
  }
  return selected;
}

export interface LocalCueOptimizeResult {
  cues: EditableCue[];
  changedCount: number;
  removedCount: number;
}

/**
 * 逐条字幕应用本地规则，不改动任何时间戳：
 * - 清理后变空的纯语气词字幕（如独立「嗯」「呃」）自动移除；
 * - 没有任何变化时原样返回输入数组引用，避免污染撤销栈。
 */
export function applyLocalRulesToCues(
  cues: readonly EditableCue[],
  rules: readonly LocalRule[],
): LocalCueOptimizeResult {
  const activeRules = rules.filter((rule) => rule.enabled);
  if (cues.length === 0 || activeRules.length === 0) {
    return { cues: cues as EditableCue[], changedCount: 0, removedCount: 0 };
  }

  const next: EditableCue[] = [];
  let changedCount = 0;
  let removedCount = 0;

  for (const cue of cues) {
    const processed = applyRulesPure(cue.text, activeRules).trim();
    if (!processed) {
      if (cue.text.trim()) {
        changedCount += 1;
        removedCount += 1;
      } else {
        // 原本就是空白占位条，保留给用户手动编辑
        next.push(cue);
      }
      continue;
    }
    if (processed !== cue.text) {
      changedCount += 1;
      next.push({ ...cue, text: processed });
    } else {
      next.push(cue);
    }
  }

  if (changedCount === 0) {
    return { cues: cues as EditableCue[], changedCount: 0, removedCount: 0 };
  }
  return { cues: next, changedCount, removedCount };
}

const SPEAKER_PREFIX_RE = /^(说话人\s*\S+?[：:])\s*/;

/** 纯文本转写结果按行应用本地规则，保留「说话人 N：」前缀不被规则误伤。 */
export function applyLocalRulesToPlainText(
  text: string,
  rules: readonly LocalRule[],
): string {
  const activeRules = rules.filter((rule) => rule.enabled);
  if (!text || activeRules.length === 0) return text;
  return text
    .split("\n")
    .map((line) => {
      if (!line.trim()) return line;
      const match = line.match(SPEAKER_PREFIX_RE);
      if (match) {
        const body = applyRulesPure(line.slice(match[0].length), activeRules).trim();
        return body ? `${match[1]}${body}` : "";
      }
      return applyRulesPure(line, activeRules).trim();
    })
    .filter((line, index, arr) => line !== "" || (index > 0 && arr[index - 1] !== ""))
    .join("\n")
    .trim();
}
