import BUILTIN_PUNCT_RULE from "~shared/builtin-punctuation-rule.json";

// 本地快速处理引擎：整套本地处理就是一串有序的「正则 find→replace」规则。
// 语气词、口头禅、标点规范、句末补标点都是预置规则，用户可在规则表里增删改、调序。
// 本文件为纯逻辑（无 DOM / 无 worker 依赖），同时被主线程与 Web Worker 复用。

export interface LocalRule {
  id: string; // 内置规则用固定 id（便于升级合并）；自定义用 uuid
  enabled: boolean;
  name: string;
  pattern: string; // 正则源串（mode "find" 时不使用，运行时从 find 现算）
  flags: string; // 如 "g" / "gi" / "gm"
  replacement: string; // "" = 删除；regex 模式支持 $1 反向引用，find 模式为纯字面量
  builtin?: boolean; // 内置预置（可改可关、不可删；可一键恢复默认）
  note?: string;
  mode?: "regex" | "find"; // 默认 "regex"；"find" = 简单查找替换（非正则，自动处理中英文边界）
  find?: string; // mode "find" 时的查找文本（字面量，非正则）
}

// 判定依据与 Rust 侧共用同一份定义，避免两端分叉后「试运行预览」与「实际听写」不一致。
const [LEGACY_DEDUPE_PUNCT_PATTERN, ADJACENT_PUNCT_PATTERN] = BUILTIN_PUNCT_RULE.patterns;
const ADJACENT_PUNCT_FLAGS = BUILTIN_PUNCT_RULE.flags;
const BUILTIN_PUNCT_REPLACEMENT = BUILTIN_PUNCT_RULE.replacement;
const BUILTIN_PUNCT_RULE_ID = BUILTIN_PUNCT_RULE.id;
const BUILTIN_PUNCT_NOTE =
  "把没有正文夹在中间的连续标点合并成更自然的结果，如“，。”→“。”；会保留“……”以及“！？”这类常见合法组合。";

const ELLIPSIS_TOKENS = new Set(["……", "..."]);
const QUESTION_TOKENS = new Set(["？", "?"]);
const EXCLAMATION_TOKENS = new Set(["！", "!"]);
const PUNCT_PRIORITY = new Map<string, number>([
  ["，", 1],
  [",", 1],
  ["、", 1],
  ["；", 2],
  [";", 2],
  ["：", 2],
  [":", 2],
  ["。", 3],
  ["．", 3],
  [".", 3],
]);
type PresetSnapshot = Pick<
  LocalRule,
  "enabled" | "name" | "pattern" | "flags" | "replacement" | "note" | "mode"
>;

// 内置规则的历代默认值。存量规则与某一版内容一致（说明用户没改过）时升级到当前预置；
// 开关也与那一版默认一致时连开关一起跟随当前预置，否则保留用户自己的开关。
const LEGACY_PRESETS: Record<string, PresetSnapshot[]> = {
  "fillers-core": [
    {
      enabled: true,
      name: "去语气词（嗯/呃/唉/哎…）",
      pattern: "(?:嗯|呃|唉|呣|哎|噢|喔|唔|咦|嗯哼|呵呵)+",
      flags: "g",
      replacement: "",
      note: "这些字几乎不构成正常词语，任意位置出现都按语气词删除。可在此自行增减。",
      mode: undefined,
    },
  ],
  "fillers-bound": [
    {
      enabled: false,
      name: "去语气词（额/啊/哦，仅独立出现）",
      pattern: "(?<=^|[\\s，。！？、；：])(?:额|啊|哦|哎)+(?=$|[\\s，。！？、；：])",
      flags: "g",
      replacement: "",
      note: "额/啊/哦 常出现在正常词语里（如“额外”“好啊”），仅在被标点或空格包围、独立成词时才删，默认关闭。",
      mode: undefined,
    },
  ],
  "fillers-soft": [
    {
      enabled: false,
      name: "去口头禅（句首：那个/这个/然后/就是说）",
      pattern: "(?<=^|[。！？\\n])\\s*(?:那个|这个|然后|就是说|你知道吧|对吧)",
      flags: "g",
      replacement: "",
      note: "这些词常有正常用法（“那个人”），仅在句首出现时删除，默认关闭，请按需开启。",
      mode: undefined,
    },
  ],
  "dedupe-punct": [
    {
      enabled: true,
      name: "合并连续重复标点",
      pattern: LEGACY_DEDUPE_PUNCT_PATTERN,
      flags: "g",
      replacement: "$1",
      note: undefined,
      mode: undefined,
    },
  ],
  "end-strip-punct": [
    {
      enabled: true,
      name: "删除句末标点",
      pattern: "[。．.！!？?、，,；;：:…]+\\s*$",
      flags: "g",
      replacement: "",
      note: "去掉结尾的句号 / 逗号等标点，适合注入到聊天框这类不想带句末标点的场景。",
      mode: undefined,
    },
  ],
};

// ---- 预置规则（只在边界明确时删改；仍会误伤正常用法的项默认关闭）----
// 顺序即执行顺序：先清理语气词/口头禅/口吃重复，再规范空格标点，最后处理句末标点。
function presets(): LocalRule[] {
  return [
    {
      id: "fillers-core",
      enabled: true,
      builtin: true,
      name: "去语气词（嗯/呃/唔）",
      pattern: "(?:嗯哼|嗯|呃|呣|唔)+",
      flags: "g",
      replacement: "",
      note: "这些字几乎不构成正常词语，任意位置出现都按语气词删除。可在此自行增减。",
    },
    {
      id: "fillers-bound",
      enabled: true,
      builtin: true,
      name: "去语气词（啊/哦/哎…，仅独立出现）",
      pattern: "(?<=^|[\\s，。！？、；：])(?:额|啊|哦|哎|唉|噢|喔|咦)+(?=[\\s，。！？、；：]+[^\\s，。！？、；：])",
      flags: "g",
      replacement: "",
      note: "这些字常出现在正常词语里（如“好啊”“哎呀”），只在被标点或空格隔开、独立成词且后面还有话时才删；单独回一句“哦。”会保留。",
    },
    {
      id: "fillers-en",
      enabled: true,
      builtin: true,
      name: "去英文语气词（um/uh/er）",
      pattern: "\\b(?:um+|uh+|er+|hmm+)\\b",
      flags: "gi",
      replacement: "",
    },
    {
      id: "dedupe-stutter",
      enabled: true,
      builtin: true,
      name: "去口吃重复（我我/这这个/然后然后）",
      pattern:
        "([我你他她它这那])\\1+(?=[\\u4e00-\\u9fa5])|(这个|那个|就是|然后|我们|现在|还是|比如说|比如|因为|所以|但是|如果|其实|可能|应该)\\2+",
      flags: "g",
      replacement: "$1$2",
      note: "只合并代词和常见虚词紧挨着的重复；“看看”“研究研究”这类正常叠词，以及“相信我，我们”这种隔着标点的不动。",
    },
    {
      id: "fillers-soft",
      enabled: true,
      builtin: true,
      name: "去句首口头禅（然后/就是说/那个，）",
      pattern: "(?<=^|[。！？\\n])[\\s，、]*(?:然后(?!呢?(?:[？?。]|$))(?:呢|的话|啊)?|就是说|那个(?=[，、])|这个(?=[，、]))",
      flags: "g",
      replacement: "",
      note: "只删句首的“然后”“就是说”，以及后面紧跟逗号的“那个”“这个”；“这个可不行”“然后呢？”这类有实际意思的不动。",
    },
    {
      id: "start-strip-punct",
      enabled: true,
      builtin: true,
      name: "删除句首标点",
      pattern: "^[ \\t]*[，。！？、；：．,.!?;:…]+[ \\t]*",
      flags: "g",
      replacement: "",
      note: "清理由句首语气词或口头禅被删除后遗留的逗号、句号等标点；保留引号和括号等有配对含义的符号。",
    },
    {
      id: "dedupe-punct",
      enabled: true,
      builtin: true,
      name: "合并连续标点",
      pattern: ADJACENT_PUNCT_PATTERN,
      flags: ADJACENT_PUNCT_FLAGS,
      replacement: BUILTIN_PUNCT_REPLACEMENT,
      note: BUILTIN_PUNCT_NOTE,
    },
    {
      id: "punct-space",
      enabled: true,
      builtin: true,
      name: "清理中文标点旁空格",
      pattern: "[ \\t]*([，。！？、；：])[ \\t]*",
      flags: "g",
      replacement: "$1",
    },
    {
      id: "trim-spaces",
      enabled: true,
      builtin: true,
      name: "合并多余空格",
      pattern: " {2,}",
      flags: "g",
      replacement: " ",
    },
    {
      id: "collapse-repeat",
      enabled: false,
      builtin: true,
      name: "折叠叠字（同字 3 连及以上）",
      pattern: "([\\u4e00-\\u9fa5])\\1{2,}",
      flags: "g",
      replacement: "$1",
      note: "用于压掉口吃式重复，但“谢谢谢”这类也会被压，默认关闭。",
    },
    {
      id: "cjk-latin-space",
      enabled: true,
      builtin: true,
      name: "中英文之间自动加空格",
      pattern:
        "(?<=[\\u4e00-\\u9fa5])(?=[A-Za-z0-9])|(?<=[A-Za-z0-9])(?=[\\u4e00-\\u9fa5])",
      flags: "g",
      replacement: " ",
      note: "中文与英文字母/数字紧挨着时自动补一个空格，已有空格则不重复添加。",
    },
    {
      id: "end-strip-punct",
      enabled: true,
      builtin: true,
      name: "删除句末标点（保留问号、感叹号）",
      pattern: "[。．.、，,；;：:]+\\s*$",
      flags: "g",
      replacement: "",
      note: "去掉结尾的句号、逗号等，问号、感叹号和省略号保留，适合发到聊天框这类不想带句号的场景。",
    },
  ];
}

export function defaultLocalRules(): LocalRule[] {
  // 深拷贝，避免外部修改污染默认表。
  return presets().map((r) => ({ ...r }));
}

const ASCII_WORD_CHAR_RE = /[A-Za-z0-9_]/;

function escapeRegExpLiteral(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

// 替换文本按纯字面量处理时，需转义 $，避免被 String.replace 解释成 $1/$& 等特殊语法。
function escapeReplacementLiteral(s: string): string {
  return s.replace(/\$/g, "$$$$");
}

/**
 * 简单查找替换（find 模式）编译为正则源串：整体转义为字面量，
 * 仅在查找词首尾恰好是英文字母/数字/下划线时才加 \b，
 * 这样英文词紧贴中文（无空格）或被空格/标点围绕时都能命中，
 * 而查找词本身是中文时不会因误加 \b 导致匹配不到。
 */
export function buildFindPattern(find: string): string {
  const escaped = escapeRegExpLiteral(find);
  const startsWord = ASCII_WORD_CHAR_RE.test(find[0] ?? "");
  const endsWord = ASCII_WORD_CHAR_RE.test(find[find.length - 1] ?? "");
  return `${startsWord ? "\\b" : ""}${escaped}${endsWord ? "\\b" : ""}`;
}

/** 校验单条规则的正则是否合法，返回 null 表示合法，否则返回错误信息。 */
export function validateRule(pattern: string, flags: string): string | null {
  if (!pattern) return null;
  try {
    new RegExp(pattern, flags || "g");
    return null;
  } catch (e) {
    return String((e as Error)?.message ?? e);
  }
}

function tokenizePunctuationCluster(cluster: string): string[] {
  const tokens: string[] = [];
  for (let i = 0; i < cluster.length; ) {
    if (cluster.startsWith("……", i)) {
      tokens.push("……");
      i += 2;
      continue;
    }
    if (cluster.startsWith("...", i)) {
      tokens.push("...");
      i += 3;
      continue;
    }
    const ch = cluster[i];
    if (ch === " " || ch === "\t") {
      i += 1;
      continue;
    }
    tokens.push(ch);
    i += 1;
  }
  return tokens;
}

function buildExpressiveSuffix(tokens: string[]): string {
  let sawQuestion = false;
  let sawExclamation = false;
  let suffix = "";

  for (const token of tokens) {
    if (QUESTION_TOKENS.has(token)) {
      if (!sawQuestion) suffix += token;
      sawQuestion = true;
      continue;
    }
    if (EXCLAMATION_TOKENS.has(token)) {
      if (!sawExclamation) suffix += token;
      sawExclamation = true;
    }
  }

  return suffix;
}

function pickStrongestPlainPunctuation(tokens: string[]): string {
  let winner = "";
  let bestRank = -1;

  for (const token of tokens) {
    const rank = PUNCT_PRIORITY.get(token) ?? -1;
    if (rank >= bestRank) {
      winner = token;
      bestRank = rank;
    }
  }

  return winner;
}

function normalizePunctuationCluster(cluster: string): string {
  const tokens = tokenizePunctuationCluster(cluster);
  if (tokens.length <= 1) return cluster.replace(/[ \t]+/g, "");

  if (tokens.some((token) => ELLIPSIS_TOKENS.has(token))) {
    let out = "";
    let sawQuestion = false;
    let sawExclamation = false;

    for (const token of tokens) {
      if (ELLIPSIS_TOKENS.has(token)) {
        out += token;
        continue;
      }
      if (QUESTION_TOKENS.has(token)) {
        if (!sawQuestion) out += token;
        sawQuestion = true;
        continue;
      }
      if (EXCLAMATION_TOKENS.has(token)) {
        if (!sawExclamation) out += token;
        sawExclamation = true;
      }
    }

    return out;
  }

  const expressiveSuffix = buildExpressiveSuffix(tokens);
  if (expressiveSuffix) return expressiveSuffix;

  return pickStrongestPlainPunctuation(tokens);
}

function isBuiltinPunctuationMergeRule(rule: LocalRule): boolean {
  return (
    rule.id === BUILTIN_PUNCT_RULE_ID &&
    rule.mode !== "find" &&
    rule.flags === ADJACENT_PUNCT_FLAGS &&
    rule.replacement === BUILTIN_PUNCT_REPLACEMENT &&
    (rule.pattern === LEGACY_DEDUPE_PUNCT_PATTERN || rule.pattern === ADJACENT_PUNCT_PATTERN)
  );
}

function matchesSnapshot(rule: LocalRule, snapshot: PresetSnapshot): boolean {
  return (
    rule.name === snapshot.name &&
    rule.pattern === snapshot.pattern &&
    rule.flags === snapshot.flags &&
    rule.replacement === snapshot.replacement &&
    rule.note === snapshot.note &&
    rule.mode === snapshot.mode
  );
}

function upgradeBuiltinRule(rule: LocalRule, preset: LocalRule): LocalRule {
  const snapshot = LEGACY_PRESETS[rule.id]?.find((item) => matchesSnapshot(rule, item));
  if (!snapshot) return { ...rule };
  return {
    ...preset,
    enabled: rule.enabled === snapshot.enabled ? preset.enabled : rule.enabled,
  };
}

/**
 * 升级合并：保留用户已存的规则（含其开关 / 编辑 / 顺序），没改过的内置规则升级到当前预置。
 * 新增的内置预置插到预置表里排在它前面的规则之后，而不是末尾：规则按顺序执行，
 * 排在“删除句末标点”之后的清理规则会让结尾重新露出标点。
 */
export function mergeLocalRules(stored: LocalRule[] | undefined): LocalRule[] {
  if (!Array.isArray(stored) || stored.length === 0) return defaultLocalRules();
  const presetRules = presets();
  const presetIds = new Set(presetRules.map((p) => p.id));
  const presetById = new Map(presetRules.map((p) => [p.id, p] as const));
  // 保留自定义规则与仍然存在的内置规则；丢弃已被产品移除的旧内置规则（如 end-period）。
  const merged = stored
    .filter((r) => !r.builtin || presetIds.has(r.id))
    .map((r) => {
      const preset = r.builtin ? presetById.get(r.id) : null;
      return preset ? upgradeBuiltinRule(r, preset) : { ...r };
    });
  const known = new Set(merged.map((r) => r.id));
  presetRules.forEach((preset, index) => {
    if (known.has(preset.id)) return;
    const earlier = new Set(presetRules.slice(0, index).map((p) => p.id));
    let at = 0;
    merged.forEach((r, i) => {
      if (earlier.has(r.id)) at = i + 1;
    });
    merged.splice(at, 0, { ...preset });
  });
  return merged;
}

interface CompiledLocalRule {
  re: RegExp;
  replacement: string;
  punctuationMerge: boolean;
}

const compiledRulesCache = new WeakMap<LocalRule[], CompiledLocalRule[]>();

function compileRules(rules: LocalRule[]): CompiledLocalRule[] {
  const cached = compiledRulesCache.get(rules);
  if (cached) return cached;
  const compiled: CompiledLocalRule[] = [];
  for (const r of rules) {
    if (!r || !r.enabled) continue;
    let re: RegExp;
    let replacement: string;
    if (r.mode === "find") {
      if (!r.find) continue;
      try {
        re = new RegExp(buildFindPattern(r.find), r.flags?.includes("i") ? "gi" : "g");
      } catch {
        continue; // 非法正则：跳过
      }
      replacement = escapeReplacementLiteral(r.replacement ?? "");
    } else {
      if (!r.pattern) continue;
      try {
        re = new RegExp(r.pattern, r.flags || "g");
      } catch {
        continue; // 非法正则：跳过
      }
      replacement = r.replacement ?? "";
    }
    compiled.push({ re, replacement, punctuationMerge: isBuiltinPunctuationMergeRule(r) });
  }
  compiledRulesCache.set(rules, compiled);
  return compiled;
}

/**
 * 纯管道：按顺序对启用规则做 find→replace（按规则数组引用自动缓存预编译正则）。
 * 单条规则非法 / 出错时跳过该条（不中断整条管道），最后统一去首尾空白。
 */
export function applyRulesPure(text: string, rules: LocalRule[]): string {
  let out = String(text ?? "");
  const compiled = compileRules(rules);
  for (const r of compiled) {
    try {
      r.re.lastIndex = 0;
      out = r.punctuationMerge
        ? out.replace(r.re, normalizePunctuationCluster)
        : out.replace(r.re, r.replacement);
    } catch {
      continue; // 替换异常（如非法 $ 引用）：跳过
    }
  }
  return out.trim();
}
