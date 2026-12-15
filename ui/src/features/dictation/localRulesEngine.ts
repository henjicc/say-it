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
  aliases?: string[]; // mode "find" 时的额外别名，命中后替换为同一个 replacement
  blacklist?: string[]; // 上下文黑名单：句中出现任一词时跳过本条规则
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

const BUILTIN_RULE_DEFAULT_BY_ID = new Map(presets().map((rule) => [rule.id, rule] as const));

const BUILTIN_RULE_EN: Record<string, { name: string; note?: string }> = {
  "fillers-core": {
    name: "Remove Chinese fillers (嗯/呃/唔)",
    note: "These characters rarely form real words and are removed wherever they appear. Customize as needed.",
  },
  "fillers-bound": {
    name: "Remove standalone Chinese fillers (啊/哦/哎…)",
    note: "These characters often appear inside normal words. Only removed when isolated by punctuation or spaces and followed by more text; standalone replies like “哦。” are kept.",
  },
  "fillers-en": {
    name: "Remove English fillers (um/uh/er)",
  },
  "dedupe-stutter": {
    name: "Deduplicate Chinese stutters (我我/这这个/然后然后)",
    note: "Collapses adjacent repeated pronouns and common function words while preserving natural reduplications and repetitions separated by punctuation.",
  },
  "fillers-soft": {
    name: "Remove leading Chinese verbal tics (然后/就是说/那个,)",
    note: "Removes leading filler phrases at the start of sentences while keeping meaningful phrases intact.",
  },
  "start-strip-punct": {
    name: "Strip leading punctuation",
    note: "Removes stray commas, periods, and other leading punctuation left after removing leading fillers, while preserving paired quotes and brackets.",
  },
  "dedupe-punct": {
    name: "Merge adjacent punctuation",
    note: "Combines consecutive punctuation with no text between them (e.g. “,.” → “.”) while keeping valid combinations like “...” and “!?”",
  },
  "punct-space": {
    name: "Trim spaces around CJK punctuation",
  },
  "trim-spaces": {
    name: "Collapse extra spaces",
  },
  "collapse-repeat": {
    name: "Collapse 3+ repeated CJK characters",
    note: "Compresses stutter-like repeats of 3 or more identical CJK characters. Disabled by default as it may affect emphatic words.",
  },
  "cjk-latin-space": {
    name: "Auto-space between CJK and Latin/digits",
    note: "Inserts a single space between adjacent Chinese characters and Latin letters or digits without duplicating existing spaces.",
  },
  "end-strip-punct": {
    name: "Strip trailing punctuation (keep ? and !)",
    note: "Removes trailing periods and commas while preserving question marks, exclamation marks, and ellipses — ideal for casual chat.",
  },
};

const BUILTIN_RULE_ZH_HANT: Record<string, { name: string; note?: string }> = {
  "fillers-core": {
    name: "去除語氣詞（嗯/呃/唔）",
    note: "這些字幾乎不構成正常詞彙，任何位置出現都會視為語氣詞刪除，可依需求自行增減。",
  },
  "fillers-bound": {
    name: "去除語氣詞（啊/哦/哎…，僅獨立出現）",
    note: "這些字常出現在正常詞彙中（如「好啊」「哎呀」），僅在被標點或空格隔開、獨立成詞且後面還有話時才刪除；單獨回覆「哦。」會保留。",
  },
  "fillers-en": {
    name: "去除英文語氣詞（um/uh/er）",
  },
  "dedupe-stutter": {
    name: "去除口吃重複（我我/這這個/然後然後）",
    note: "只合併代名詞與常見虛詞緊鄰的重複；「看看」「研究研究」等正常疊詞，以及被標點隔開的重複不受影響。",
  },
  "fillers-soft": {
    name: "去除句首口頭禪（然後/就是說/那個，）",
    note: "只刪除出現在句首的口頭禪，保留有實際語意的說法。",
  },
  "start-strip-punct": {
    name: "刪除句首殘留標點",
    note: "清除去除句首口頭禪後殘留的孤立逗號、句號等標點，保留成對引號與括號。",
  },
  "dedupe-punct": {
    name: "合併連續重複標點",
    note: "將沒有正文夾在中間的連續標點合併為更自然的結果（如「，。」→「。」），並保留「……」與「！？」等合法組合。",
  },
  "punct-space": {
    name: "清理中文標點前後多餘空格",
  },
  "trim-spaces": {
    name: "合併連續多餘空格",
  },
  "collapse-repeat": {
    name: "壓縮連續 3 次以上重複中文字",
    note: "將連續重複 3 次以上的單個中文字壓縮為一次，預設關閉以免影響強調語氣。",
  },
  "cjk-latin-space": {
    name: "中英文與數字之間自動補空格",
    note: "在相鄰的中文字與英文字母或數字之間插入單個半形空格，不會重複累加既有空格。",
  },
  "end-strip-punct": {
    name: "刪除句末標點（保留問號與驚嘆號）",
    note: "移除結尾的句號與逗號等標點，同時保留問號、驚嘆號與刪節號，適合聊天輸入情境。",
  },
};

/** 仅对未改动的内置规则名称按当前界面语言展示，保留用户任何自定义修改。 */
export function displayLocalRuleName(rule: LocalRule, locale: "zh-Hans" | "zh-Hant" | "en" = "zh-Hans"): string {
  if (locale !== "zh-Hans" && rule.builtin) {
    const orig = BUILTIN_RULE_DEFAULT_BY_ID.get(rule.id);
    const localized = locale === "zh-Hant" ? BUILTIN_RULE_ZH_HANT[rule.id] : BUILTIN_RULE_EN[rule.id];
    if (orig && localized && rule.name === orig.name) {
      return localized.name;
    }
  }
  return rule.name;
}

/** 仅对未改动的内置规则说明按当前界面语言展示，保留用户任何自定义修改。 */
export function displayLocalRuleNote(rule: LocalRule, locale: "zh-Hans" | "zh-Hant" | "en" = "zh-Hans"): string | undefined {
  if (locale !== "zh-Hans" && rule.builtin) {
    const orig = BUILTIN_RULE_DEFAULT_BY_ID.get(rule.id);
    const localized = locale === "zh-Hant" ? BUILTIN_RULE_ZH_HANT[rule.id] : BUILTIN_RULE_EN[rule.id];
    if (orig && localized && rule.note === orig.note) {
      return localized.note;
    }
  }
  return rule.note;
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

function isAsciiWordChar(ch: string | undefined): boolean {
  if (!ch) return false;
  const code = ch.charCodeAt(0);
  return (
    (code >= 48 && code <= 57) ||
    (code >= 65 && code <= 90) ||
    (code >= 97 && code <= 122) ||
    code === 95
  );
}

interface ContextTerm {
  raw: string;
  lower: string;
  startsWord: boolean;
  endsWord: boolean;
  firstLower: string;
}

function makeContextTerm(raw: string): ContextTerm | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const lower = trimmed.toLowerCase();
  return {
    raw: trimmed,
    lower,
    startsWord: isAsciiWordChar(trimmed[0]),
    endsWord: isAsciiWordChar(trimmed[trimmed.length - 1]),
    firstLower: lower[0] ?? "",
  };
}

function matchesTermAt(text: string, lowerText: string, index: number, term: ContextTerm, ignoreCase: boolean): number {
  if (term.startsWord && index > 0 && isAsciiWordChar(text[index - 1])) return -1;
  const target = ignoreCase ? term.lower : term.raw;
  const source = ignoreCase ? lowerText : text;
  if (!source.startsWith(target, index)) return -1;
  const end = index + target.length;
  if (term.endsWord && end < text.length && isAsciiWordChar(text[end])) return -1;
  return end;
}

function textHasBlacklist(text: string, lowerText: string, terms: ContextTerm[]): boolean {
  for (const term of terms) {
    let pos = lowerText.indexOf(term.lower);
    while (pos !== -1) {
      if (matchesTermAt(text, lowerText, pos, term, true) !== -1) return true;
      pos = lowerText.indexOf(term.lower, pos + 1);
    }
  }
  return false;
}

interface CompiledFindRule {
  replacement: string;
  blacklist: ContextTerm[];
}

interface CompiledFindTerm {
  matcher: ContextTerm;
  ignoreCase: boolean;
  ruleIdx: number;
  order: number;
}

interface CompiledFindBatch {
  kind: "findBatch";
  rules: CompiledFindRule[];
  buckets: Map<string, CompiledFindTerm[]>;
}

interface CompiledRegexRule {
  kind: "regex";
  re: RegExp;
  replacement: string;
  punctuationMerge: boolean;
  blacklist: ContextTerm[];
}

type CompiledStep = CompiledFindBatch | CompiledRegexRule;

function compileFindBatch(rules: LocalRule[]): CompiledFindBatch {
  const compiledRules: CompiledFindRule[] = [];
  const buckets = new Map<string, CompiledFindTerm[]>();
  let order = 0;
  for (const rule of rules) {
    const ruleIdx = compiledRules.length;
    const ignoreCase = rule.flags?.includes("i") ?? false;
    const blacklist = (rule.blacklist ?? [])
      .map(makeContextTerm)
      .filter((item): item is ContextTerm => item !== null);
    compiledRules.push({ replacement: rule.replacement ?? "", blacklist });
    const rawTerms: string[] = [];
    if (rule.find) rawTerms.push(rule.find);
    if (Array.isArray(rule.aliases)) {
      for (const alias of rule.aliases) {
        if (typeof alias === "string" && alias.trim()) rawTerms.push(alias);
      }
    }
    for (const raw of rawTerms) {
      const matcher = makeContextTerm(raw);
      if (!matcher || !matcher.firstLower) continue;
      let list = buckets.get(matcher.firstLower);
      if (!list) {
        list = [];
        buckets.set(matcher.firstLower, list);
      }
      list.push({ matcher, ignoreCase, ruleIdx, order: order++ });
    }
  }
  for (const list of buckets.values()) {
    list.sort((a, b) => b.matcher.raw.length - a.matcher.raw.length || a.order - b.order);
  }
  return { kind: "findBatch", rules: compiledRules, buckets };
}

function applyFindBatch(text: string, batch: CompiledFindBatch): string {
  if (!text || batch.buckets.size === 0) return text;
  const lowerText = text.toLowerCase();
  const blacklistCache: (boolean | undefined)[] = new Array(batch.rules.length);
  let out = "";
  let last = 0;
  let i = 0;
  while (i < text.length) {
    const candidates = batch.buckets.get(lowerText[i]);
    if (!candidates) {
      i += 1;
      continue;
    }
    let matchedEnd = -1;
    let matchedRuleIdx = -1;
    for (const candidate of candidates) {
      const end = matchesTermAt(text, lowerText, i, candidate.matcher, candidate.ignoreCase);
      if (end === -1) continue;
      const ruleIdx = candidate.ruleIdx;
      let blocked = blacklistCache[ruleIdx];
      if (blocked === undefined) {
        const terms = batch.rules[ruleIdx].blacklist;
        blocked = terms.length > 0 && textHasBlacklist(text, lowerText, terms);
        blacklistCache[ruleIdx] = blocked;
      }
      if (blocked) continue;
      matchedEnd = end;
      matchedRuleIdx = ruleIdx;
      break;
    }
    if (matchedEnd !== -1) {
      out += text.slice(last, i) + batch.rules[matchedRuleIdx].replacement;
      last = matchedEnd;
      i = matchedEnd;
    } else {
      i += 1;
    }
  }
  return last === 0 ? text : out + text.slice(last);
}

const compiledRulesCache = new WeakMap<LocalRule[], CompiledStep[]>();

function compileRules(rules: LocalRule[]): CompiledStep[] {
  const cached = compiledRulesCache.get(rules);
  if (cached) return cached;
  const steps: CompiledStep[] = [];
  const enabled = rules.filter((r) => Boolean(r && r.enabled));
  let idx = 0;
  while (idx < enabled.length) {
    if (enabled[idx].mode === "find") {
      const start = idx;
      while (idx < enabled.length && enabled[idx].mode === "find") idx += 1;
      const batch = compileFindBatch(enabled.slice(start, idx));
      if (batch.buckets.size > 0) steps.push(batch);
      continue;
    }
    const r = enabled[idx++];
    if (!r.pattern) continue;
    let re: RegExp;
    try {
      re = new RegExp(r.pattern, r.flags || "g");
    } catch {
      continue; // 非法正则：跳过
    }
    const blacklist = (r.blacklist ?? [])
      .map(makeContextTerm)
      .filter((item): item is ContextTerm => item !== null);
    steps.push({
      kind: "regex",
      re,
      replacement: r.replacement ?? "",
      punctuationMerge: isBuiltinPunctuationMergeRule(r),
      blacklist,
    });
  }
  compiledRulesCache.set(rules, steps);
  return steps;
}

export interface DefaultFindMask {
  mode: "stars" | "custom";
  customMask: string;
}

export interface ApplyRulesOptions {
  /** 是否对结果做首尾 trim，听写默认 true；实时字幕保留换行传 false。 */
  trim?: boolean;
  /** 开启词内分隔符/全半角宽容查找（实时字幕过滤使用）。 */
  fuzzyFind?: boolean;
  /** `find` 规则 replacement 为空时的默认遮挡方式（实时字幕过滤使用）。 */
  defaultFindMask?: DefaultFindMask;
}

function toHalfwidthChar(ch: string): string {
  const code = ch.charCodeAt(0);
  if (code === 0x3000) return " ";
  if (code >= 0xff01 && code <= 0xff5e) return String.fromCharCode(code - 0xfee0);
  return ch;
}

const FUZZY_SEP_RE = /[\s._\-·•・'’"`/\\*~|\u200B\u200C\u200D\uFEFF]/;
const FUZZY_ASCII_ALNUM_RE = /^[A-Za-z0-9]$/;

interface FuzzyNormChar {
  ch: string;
  rawHw: string;
  start: number;
  end: number;
}

function normalizeFuzzyChars(text: string): FuzzyNormChar[] {
  const out: FuzzyNormChar[] = [];
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i)!;
    const raw = String.fromCodePoint(cp);
    const next = i + raw.length;
    const hw = toHalfwidthChar(raw);
    if (hw === "\n" || hw === "\r") {
      out.push({ ch: "\n", rawHw: "\n", start: i, end: next });
    } else if (!FUZZY_SEP_RE.test(hw)) {
      out.push({ ch: hw.toLowerCase(), rawHw: hw, start: i, end: next });
    }
    i = next;
  }
  return out;
}

export function normalizeFuzzyFindKey(text: string): string {
  return normalizeFuzzyChars(text)
    .filter((item) => item.ch !== "\n")
    .map((item) => item.ch)
    .join("");
}

function applyFuzzyFindRules(
  text: string,
  rules: LocalRule[],
  defaultMask?: DefaultFindMask,
): string {
  if (!text || rules.length === 0) return text;
  const compiledRules = rules.map((rule) => ({
    replacement: rule.replacement ?? "",
    blacklist: (rule.blacklist ?? [])
      .map(makeContextTerm)
      .filter((item): item is ContextTerm => item !== null),
  }));
  const patterns: Array<{
    lowerChars: string[];
    rawHwChars: string[];
    ignoreCase: boolean;
    ruleIdx: number;
  }> = [];
  rules.forEach((rule, ruleIdx) => {
    const ignoreCase = rule.flags?.includes("i") ?? true;
    const rawTerms = [rule.find ?? "", ...(rule.aliases ?? [])]
      .map((s) => s.trim())
      .filter(Boolean);
    for (const phrase of rawTerms) {
      const items = normalizeFuzzyChars(phrase).filter((c) => c.ch !== "\n");
      if (items.length === 0) continue;
      patterns.push({
        lowerChars: items.map((c) => c.ch),
        rawHwChars: items.map((c) => c.rawHw),
        ignoreCase,
        ruleIdx,
      });
    }
  });
  if (patterns.length === 0) return text;
  patterns.sort((a, b) => b.lowerChars.length - a.lowerChars.length);

  const norm = normalizeFuzzyChars(text);
  const lowerText = text.toLowerCase();
  const blacklistCache: (boolean | undefined)[] = new Array(compiledRules.length);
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
      const len = p.lowerChars.length;
      if (i + len > norm.length) continue;
      const startAscii = FUZZY_ASCII_ALNUM_RE.test(p.lowerChars[0]);
      if (startAscii && norm[i].start > 0) {
        const prev = toHalfwidthChar(text[norm[i].start - 1]);
        if (FUZZY_ASCII_ALNUM_RE.test(prev)) continue;
      }
      let ok = true;
      for (let k = 0; k < len; k += 1) {
        const match = p.ignoreCase
          ? norm[i + k].ch === p.lowerChars[k]
          : norm[i + k].rawHw === p.rawHwChars[k];
        if (!match) {
          ok = false;
          break;
        }
      }
      if (!ok) continue;
      const endPos = norm[i + len - 1].end;
      const endAscii = FUZZY_ASCII_ALNUM_RE.test(p.lowerChars[len - 1]);
      if (endAscii && endPos < text.length) {
        const next = toHalfwidthChar(text[endPos]);
        if (FUZZY_ASCII_ALNUM_RE.test(next)) continue;
      }
      let blocked = blacklistCache[p.ruleIdx];
      if (blocked === undefined) {
        const bl = compiledRules[p.ruleIdx].blacklist;
        blocked = bl.length > 0 && textHasBlacklist(text, lowerText, bl);
        blacklistCache[p.ruleIdx] = blocked;
      }
      if (blocked) continue;
      hit = p;
      break;
    }
    if (hit) {
      const startPos = norm[i].start;
      const endPos = norm[i + hit.lowerChars.length - 1].end;
      out += text.slice(cursor, startPos);
      const explicit = compiledRules[hit.ruleIdx].replacement;
      if (explicit) {
        out += explicit;
      } else if (defaultMask) {
        out += defaultMask.mode === "custom"
          ? defaultMask.customMask
          : "*".repeat(Math.max(3, Math.min(hit.lowerChars.length, 6)));
      }
      cursor = endPos;
      i += hit.lowerChars.length;
    } else {
      i += 1;
    }
  }
  return out + text.slice(cursor);
}

/**
 * 纯管道：按顺序对启用规则做 find→replace（查找替换批处理按首字符分桶单趟扫描，
 * 支持上千词条低延迟匹配、别名与上下文黑名单；可选启用模糊分隔符匹配与默认遮挡，供实时字幕过滤共用）。
 */
export function applyRulesPure(
  text: string,
  rules: LocalRule[],
  options?: ApplyRulesOptions,
): string {
  let out = String(text ?? "");
  const shouldTrim = options?.trim !== false;
  if (options?.fuzzyFind) {
    const enabled = rules.filter((r) => Boolean(r && r.enabled));
    let idx = 0;
    while (idx < enabled.length) {
      if (enabled[idx].mode === "find") {
        const start = idx;
        while (idx < enabled.length && enabled[idx].mode === "find") idx += 1;
        out = applyFuzzyFindRules(out, enabled.slice(start, idx), options.defaultFindMask);
        continue;
      }
      const r = enabled[idx++];
      if (!r.pattern) continue;
      const blacklist = (r.blacklist ?? [])
        .map(makeContextTerm)
        .filter((item): item is ContextTerm => item !== null);
      if (blacklist.length > 0 && textHasBlacklist(out, out.toLowerCase(), blacklist)) {
        continue;
      }
      try {
        const re = new RegExp(r.pattern, r.flags || "g");
        out = out.replace(re, r.replacement ?? "");
      } catch {
        continue;
      }
    }
    return shouldTrim ? out.trim() : out;
  }

  const steps = compileRules(rules);
  for (const step of steps) {
    if (step.kind === "findBatch") {
      out = applyFindBatch(out, step);
      continue;
    }
    if (step.blacklist.length > 0 && textHasBlacklist(out, out.toLowerCase(), step.blacklist)) {
      continue;
    }
    try {
      step.re.lastIndex = 0;
      out = step.punctuationMerge
        ? out.replace(step.re, normalizePunctuationCluster)
        : out.replace(step.re, step.replacement);
    } catch {
      continue; // 替换异常（如非法 $ 引用）：跳过
    }
  }
  return shouldTrim ? out.trim() : out;
}

const TERM_SPLIT_RE = /[,，、|]+/;

export function splitRuleTerms(raw: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(TERM_SPLIT_RE)) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const key = trimmed.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(trimmed);
  }
  return out;
}

/** 将查找替换规则序列化为纯文本，便于批量编辑数千词条。 */
export function serializeFindRulesToText(rules: LocalRule[]): string {
  const lines: string[] = [];
  for (const r of rules) {
    if (r.mode !== "find") continue;
    const terms = [r.find ?? "", ...(r.aliases ?? [])].map((t) => t.trim()).filter(Boolean);
    if (terms.length === 0) continue;
    const prefix = r.enabled ? "" : "# ";
    const caseTag = !(r.flags?.includes("i") ?? true) ? "[Aa] " : "";
    const blacklist = (r.blacklist ?? []).map((b) => b.trim()).filter(Boolean);
    const blSuffix = blacklist.length > 0 ? ` ! ${blacklist.join(", ")}` : "";
    lines.push(`${prefix}${caseTag}${terms.join(", ")} = ${r.replacement ?? ""}${blSuffix}`);
  }
  return lines.join("\n");
}

function splitUnescapedBlacklist(raw: string): { main: string; blacklist: string[] } {
  const idx = raw.search(/\s[!！]\s*/);
  if (idx === -1) return { main: raw, blacklist: [] };
  const main = raw.slice(0, idx);
  const rest = raw.slice(idx).replace(/^\s*[!！]\s*/, "");
  return { main, blacklist: splitRuleTerms(rest) };
}

/** 解析纯文本为查找替换规则列表，支持 `原词1, 原词2 = 替换词 ! 黑名单词1, 黑名单词2` 及 `[Aa]` 区分大小写。 */
export function parseFindRulesFromText(
  text: string,
  options?: { allowBareTerm?: boolean },
): LocalRule[] {
  const rules: LocalRule[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i].trim();
    if (!rawLine || rawLine.startsWith("#") || rawLine.startsWith("//")) continue;
    let body = rawLine;
    let ignoreCase = true;
    if (body.startsWith("[Aa]")) {
      ignoreCase = false;
      body = body.slice(4).trimStart();
    }
    const sepMatch = body.match(/\s*(?:=>|->|→|=|\t)\s*/);
    let left: string;
    let rightRaw: string;
    if (!sepMatch || sepMatch.index === undefined) {
      if (!options?.allowBareTerm) continue;
      const splitBl = splitUnescapedBlacklist(body);
      left = splitBl.main.trim();
      rightRaw = splitBl.blacklist.length > 0 ? ` ! ${splitBl.blacklist.join(", ")}` : "";
    } else {
      left = body.slice(0, sepMatch.index).trim();
      rightRaw = body.slice(sepMatch.index + sepMatch[0].length);
    }
    const terms = splitRuleTerms(left);
    if (terms.length === 0) continue;
    const { main: replacementRaw, blacklist } = splitUnescapedBlacklist(rightRaw);
    const [find, ...aliases] = terms;
    rules.push({
      id: typeof crypto !== "undefined" && crypto.randomUUID ? crypto.randomUUID() : `find-${i}-${Date.now()}`,
      enabled: true,
      name: "",
      pattern: "",
      flags: ignoreCase ? "gi" : "g",
      replacement: replacementRaw.trim(),
      mode: "find",
      find,
      ...(aliases.length > 0 ? { aliases } : {}),
      ...(blacklist.length > 0 ? { blacklist } : {}),
    });
  }
  return rules;
}

/** 将非内置的自定义正则规则序列化为纯文本：`/pattern/flags => replacement [! blacklist]`。 */
export function serializeRegexRulesToText(rules: LocalRule[]): string {
  const lines: string[] = [];
  for (const r of rules) {
    if (r.mode === "find" || r.builtin || !r.pattern) continue;
    const flags = r.flags || "g";
    const blacklist = (r.blacklist ?? []).map((b) => b.trim()).filter(Boolean);
    const blSuffix = blacklist.length > 0 ? ` ! ${blacklist.join(", ")}` : "";
    const prefix = r.enabled ? "" : "# ";
    lines.push(`${prefix}/${r.pattern}/${flags} => ${r.replacement ?? ""}${blSuffix}`);
  }
  return lines.join("\n");
}

/** 解析纯文本为自定义正则规则列表，返回解析结果和逐行校验错误。 */
export function parseRegexRulesFromText(
  text: string,
  locale: "zh-Hans" | "zh-Hant" | "en" = "zh-Hans",
): { rules: LocalRule[]; errors: string[] } {
  const rules: LocalRule[] = [];
  const errors: string[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i].trim();
    if (!rawLine || rawLine.startsWith("#") || rawLine.startsWith("//")) continue;
    const sepIdx = rawLine.indexOf("=>");
    if (sepIdx === -1) {
      errors.push(
        locale === "en"
          ? `Line ${i + 1}: missing "=>" separator`
          : locale === "zh-Hant"
            ? `第 ${i + 1} 行缺少 "=>" 分隔符號`
            : `第 ${i + 1} 行缺少 "=>" 分隔符`,
      );
      continue;
    }
    const left = rawLine.slice(0, sepIdx).trim();
    const rightRaw = rawLine.slice(sepIdx + 2);
    const { main: replacementRaw, blacklist } = splitUnescapedBlacklist(rightRaw);
    let pattern = left;
    let flags = "g";
    const literal = left.match(/^\/(.+)\/([gims]*)$/);
    if (literal) {
      pattern = literal[1];
      flags = literal[2] || "g";
    }
    if (!pattern) {
      errors.push(
        locale === "en"
          ? `Line ${i + 1}: empty regular expression`
          : locale === "zh-Hant"
            ? `第 ${i + 1} 行正規表示式為空`
            : `第 ${i + 1} 行正则表达式为空`,
      );
      continue;
    }
    const err = validateRule(pattern, flags);
    if (err) {
      errors.push(
        locale === "en"
          ? `Line ${i + 1}: invalid regex: ${err}`
          : locale === "zh-Hant"
            ? `第 ${i + 1} 行正規表示式無效：${err}`
            : `第 ${i + 1} 行正则无效：${err}`,
      );
      continue;
    }
    rules.push({
      id: typeof crypto !== "undefined" && crypto.randomUUID ? crypto.randomUUID() : `regex-${i}-${Date.now()}`,
      enabled: true,
      name: pattern.length > 24 ? `${pattern.slice(0, 24)}…` : pattern,
      pattern,
      flags,
      replacement: replacementRaw.trim(),
      ...(blacklist.length > 0 ? { blacklist } : {}),
    });
  }
  return { rules, errors };
}
