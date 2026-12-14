import { t, type MessageKey } from "@/i18n";
import type {
  AlignedLine,
  OptimizedSegment,
  TranscriptionResult,
  TranscriptionSentence,
  TranscriptionWord,
} from "@/store/useTranscriptionStore";

export interface SubtitleCue {
  index: number;
  beginMs: number;
  endMs: number;
  text: string;
  speakerId?: string;
}

export interface BuildCueOptions {
  maxWidth?: number;
  mergeGapMs?: number;
  /** 开启智能排版：中英空格、常见词与词库大小写规范、去除字幕行尾多余标点。默认开启。 */
  smartFormat?: boolean;
  /** 是否去除字幕行尾的逗号/句号/顿号/分号（保留问号、感叹号、省略号）。默认随 smartFormat 开启。 */
  stripTrailingPunctuation?: boolean;
  /** 用户热词/自定义词，含拉丁字母的条目自动参与大小写规范化。 */
  customTerms?: readonly string[];
}

export const DEFAULT_SUBTITLE_MAX_WIDTH = 22;
const DEFAULT_MERGE_GAP_MS = 400;
const PAUSE_SPLIT_GAP_MS = 280;
const MICRO_PAUSE_GAP_MS = 120;
const MIN_CUE_MS = 300;
const STRONG_PUNCT_RE = /[。！？!?;；]$/;
const SOFT_PUNCT_RE = /[，,、：:]$/;
const CLAUSE_SPLIT_PUNCT_RE = /[，,。！？!?;；：:]$/;
const TRAILING_SOFT_PUNCT_RE = /[，,。．、；;]+$/;
const CJK_CHAR_RE = /[\u3400-\u9fff\uF900-\uFAFF]/;
const LATIN_OR_DIGIT_RE = /[A-Za-z0-9]/;
const SPOKEN_PARTICLE_END_RE = /[啊呢吧嘛呀啦哦哟哈呗]$/;
const CLAUSE_START_RE = /^(?:所以|但是|不过|而且|然后|接着|另外|其实|比如|于是|因为|如果|虽然|只要|甚至|并且|或者|要么|还有|以及|同时|一边|那就|就能|就可以|可以直接|用来|分享|切换|打开|生成|完成|来进行|来完成|来设计)/;
/** 仅当左侧最后一个分词本身就是单字时才视为悬挂词尾，避免误伤「清单」「大小」等多字词的尾字。 */
const DANGLING_SINGLE_WORD_RE = /^[的地得着过在从把被向对和与及或但而且还也都就才给叫让使更最很太不没别将会能想来去跑做写看听使用拿找开关点按无非未超全半单双多纯零免防反新老大小每各某该其此这那]$/;
const DANGLING_PHRASE_END_RE = /(?:还有|以及|或者|并且|而且|但是|不过|所以|因为|如果|虽然|只要|即使|甚至|于是|另外|接着|然后|一边|一面|一方面|同时|不仅|不但|要么|与其|能够|可以|需要|必须|应该|打算|准备|开始|继续|正在|已经|一直|经常|特别|非常|完全|直接|比较|有点|尽量|用来|独立|快速|自动|彻底|这个|那个|这种|那种|这么|那么|这些|那些|什么|怎么|为什么|每个|各种|整套|整个|所有|一些|一项项|切换)$/;
const QUANTIFIER_END_RE = /(?:一个|一台|一份|一套|一种|一场|一段|一条|一张|一次)$/;
const QUANTIFIER_START_RE = /^(?:一个|一台|一份|一套|一种|这么一个|这么一台)/;
const LONG_MODIFIER_RIGHT_RE = /^[\u4e00-\u9fffA-Za-z0-9]{2,8}的/;
const SHORT_ORPHAN_MODIFIER_RIGHT_RE = /^[\u4e00-\u9fff]{1,3}的/;
const STRUCTURAL_RIGHT_RE = /^[的地得着过了吗呢吧啊嘛呀啦里]/;
const MODIFIER_HEAD_RE = /[的地得][\u4e00-\u9fff]{1,3}$/;
const DEPENDENT_RIGHT_RE = /^(?:工具|软件|系统|平台|方案|界面|文档|测试|功能|模式|流程|应用|程序|文件|音频|视频|字幕|模型|服务|设计|开发|手机|电脑|平板|工作台|项目|文件夹|代码|资料|转换|的时候|之后|之前|以后|以前|里面|上面|下面|旁边|的话|一样|左右|一下|一点)/;

const zhWordSegmenter =
  typeof Intl !== "undefined" && typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter("zh-CN", { granularity: "word" })
    : null;

function computeWordBoundaries(text: string): Set<number> {
  const boundaries = new Set<number>([0, text.length]);
  if (!zhWordSegmenter) return boundaries;
  for (const segment of zhWordSegmenter.segment(text)) {
    boundaries.add(segment.index);
    boundaries.add(segment.index + segment.segment.length);
  }
  return boundaries;
}

function lastWordOf(text: string): string {
  if (!text) return "";
  if (!zhWordSegmenter) return text[text.length - 1] || "";
  let last = "";
  for (const segment of zhWordSegmenter.segment(text)) {
    const trimmed = segment.segment.trim();
    if (trimmed) last = trimmed;
  }
  return last;
}

/** 评估在 left / right 之间断句的语言学代价（越低越适合断句）。 */
function linguisticBreakCost(left: string, right: string, onWordBoundary: boolean): number {
  const trimmedLeft = left.trimEnd();
  const trimmedRight = right.trimStart();
  if (!trimmedLeft || !trimmedRight) return 200;

  let cost = 0;
  if (!onWordBoundary) cost += 120;

  if (STRONG_PUNCT_RE.test(trimmedLeft)) return cost - 95;
  if (SOFT_PUNCT_RE.test(trimmedLeft)) return cost - 78;

  if (SPOKEN_PARTICLE_END_RE.test(trimmedLeft)) cost -= 46;
  if (CLAUSE_START_RE.test(trimmedRight)) cost -= 38;
  if (/[是为做用有成]$/.test(trimmedLeft) && QUANTIFIER_START_RE.test(trimmedRight)) {
    cost -= 18;
  }
  if (STRUCTURAL_RIGHT_RE.test(trimmedRight)) cost += 90;
  if (DANGLING_SINGLE_WORD_RE.test(lastWordOf(trimmedLeft))) cost += 85;
  if (DANGLING_PHRASE_END_RE.test(trimmedLeft)) cost += 75;
  if (QUANTIFIER_END_RE.test(trimmedLeft)) {
    // 动宾+数量词后若接长「……的……」定语链，允许在其后换行，避免被迫腰斩定语内部；紧接短名词时则保持不拆
    cost += LONG_MODIFIER_RIGHT_RE.test(trimmedRight) ? 10 : 72;
  }
  if (SHORT_ORPHAN_MODIFIER_RIGHT_RE.test(trimmedRight) && !QUANTIFIER_END_RE.test(trimmedLeft)) {
    cost += 42;
  }
  if (DEPENDENT_RIGHT_RE.test(trimmedRight)) cost += 58;
  if (MODIFIER_HEAD_RE.test(trimmedLeft) && DEPENDENT_RIGHT_RE.test(trimmedRight)) cost += 85;
  return cost;
}

/** 为单条字幕寻找靠近 targetRatio（0~1）的最合理中文/英文词边界拆分字符位置。 */
export function findBestSplitOffset(text: string, targetRatio = 0.5): number {
  const trimmed = text.trim();
  if (trimmed.length <= 1) return trimmed.length;
  const boundaries = computeWordBoundaries(trimmed);
  const clampedRatio = Math.max(0.15, Math.min(0.85, targetRatio));
  const targetPos = trimmed.length * clampedRatio;

  let bestPos = Math.max(1, Math.min(trimmed.length - 1, Math.round(targetPos)));
  let bestScore = Number.POSITIVE_INFINITY;

  for (let i = 1; i < trimmed.length; i += 1) {
    const prev = trimmed[i - 1];
    const next = trimmed[i];
    if (LATIN_OR_DIGIT_RE.test(prev) && LATIN_OR_DIGIT_RE.test(next)) continue;

    const left = trimmed.slice(0, i);
    const right = trimmed.slice(i);
    if (!left.trim() || !right.trim()) continue;

    const onBoundary = boundaries.has(i) || /\s/.test(prev) || /\s/.test(next);
    const distancePenalty = (Math.abs(i - targetPos) / Math.max(4, trimmed.length)) * 90;
    const score = linguisticBreakCost(left, right, onBoundary) + distancePenalty;
    if (score < bestScore) {
      bestScore = score;
      bestPos = i;
    }
  }
  return bestPos;
}

/** 常见软件/科技专有名词标准大小写映射（按完整英文词边界匹配，避免误伤普通单词）。 */
const KNOWN_TERM_CASING: Readonly<Record<string, string>> = {
  app: "App",
  apps: "Apps",
  ui: "UI",
  ux: "UX",
  ai: "AI",
  api: "API",
  apis: "APIs",
  sdk: "SDK",
  ide: "IDE",
  cli: "CLI",
  ios: "iOS",
  macos: "macOS",
  iphone: "iPhone",
  ipad: "iPad",
  chatgpt: "ChatGPT",
  openai: "OpenAI",
  codex: "Codex",
  claude: "Claude",
  cursor: "Cursor",
  github: "GitHub",
  gitlab: "GitLab",
  vscode: "VS Code",
  xcode: "Xcode",
  docker: "Docker",
  ffmpeg: "FFmpeg",
  figma: "Figma",
  typescript: "TypeScript",
  javascript: "JavaScript",
  python: "Python",
  rust: "Rust",
  tauri: "Tauri",
  react: "React",
  vue: "Vue",
  nextjs: "Next.js",
  nodejs: "Node.js",
  deepseek: "DeepSeek",
  qwen: "Qwen",
  gemini: "Gemini",
  vivo: "vivo",
  oppo: "OPPO",
  huawei: "Huawei",
  xiaomi: "Xiaomi",
  srt: "SRT",
  vtt: "VTT",
  lrc: "LRC",
  pdf: "PDF",
  spec: "Spec",
  mcp: "MCP",
  llm: "LLM",
  ocr: "OCR",
  asr: "ASR",
  gpu: "GPU",
  cpu: "CPU",
  url: "URL",
  http: "HTTP",
  https: "HTTPS",
  json: "JSON",
  html: "HTML",
  css: "CSS",
  sql: "SQL",
  ppt: "PPT",
  excel: "Excel",
  word: "Word",
  wechat: "WeChat",
  mac: "Mac",
  windows: "Windows",
  linux: "Linux",
  android: "Android",
  ok: "OK",
};

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * 规整中英混排文本：
 * 1. 中文字与拉丁字母/数字之间补单个半角空格；
 * 2. 常见软件/科技词与用户自定义词库保持规范大小写；
 * 3. 可选清理字幕行尾的逗号、句号等弱标点（保留问号/感叹号/省略号）。
 */
export function formatTypography(
  text: string,
  options: { stripTrailingPunctuation?: boolean; customTerms?: readonly string[] } = {},
) {
  let out = text.replace(/\s+/g, " ").trim();
  if (!out) return "";

  // 中英文、中文与数字之间补空格（盘古空格）
  out = out
    .replace(/([\u3400-\u9fff\uF900-\uFAFF])([A-Za-z0-9])/g, "$1 $2")
    .replace(/([A-Za-z0-9])([\u3400-\u9fff\uF900-\uFAFF])/g, "$1 $2");

  // 合并词库：用户自定义含拉丁字母的热词优先级高于内置词表
  const termMap = new Map<string, string>(Object.entries(KNOWN_TERM_CASING));
  if (options.customTerms) {
    for (const raw of options.customTerms) {
      const trimmed = raw.trim();
      if (!trimmed || !/[A-Za-z]/.test(trimmed)) continue;
      termMap.set(trimmed.toLowerCase(), trimmed);
    }
  }

  // 先替换含空格的多词短语（如 "Claude Code"），再按单词边界替换单词
  const phrases = Array.from(termMap.entries()).filter(([key]) => key.includes(" "));
  for (const [lower, canonical] of phrases) {
    const re = new RegExp(`(?<![A-Za-z0-9])${escapeRegExp(lower)}(?![A-Za-z0-9])`, "gi");
    out = out.replace(re, canonical);
  }
  out = out.replace(/(?<![A-Za-z0-9])[A-Za-z][A-Za-z0-9.+-]*(?![A-Za-z0-9])/g, (token) => {
    return termMap.get(token.toLowerCase()) ?? token;
  });

  if (options.stripTrailingPunctuation) {
    out = out.replace(TRAILING_SOFT_PUNCT_RE, "").trim();
  }
  return out;
}

/** 视觉宽度估算：中文 1，英文/数字按实际字符 0.55，空格与标点 0.35~0.6。 */
export function textWidth(text: string) {
  let width = 0;
  for (const char of text) {
    if (/\s/.test(char)) {
      width += 0.3;
    } else if (CJK_CHAR_RE.test(char)) {
      width += 1;
    } else if (LATIN_OR_DIGIT_RE.test(char)) {
      width += 0.55;
    } else {
      width += 0.5;
    }
  }
  return width;
}

function speakerIdOf(sentence: TranscriptionSentence) {
  if (sentence.speakerId === null || sentence.speakerId === undefined) return undefined;
  return String(sentence.speakerId);
}

function wordText(word: TranscriptionWord) {
  return `${word.text || ""}${word.punctuation || ""}`.trim();
}

/**
 * 兜底词拼接（无 sentence.text 原句可锚定时使用）：
 * 尊重 BPE 模型自带的前导空格，并避免把单个英文词的 BPE 子词（如 v+ivo、Chat+G+PT）强行劈开。
 */
function joinWordTexts(words: TranscriptionWord[]) {
  let acc = "";
  let prevWord: TranscriptionWord | null = null;
  for (const word of words) {
    const raw = word.text || "";
    const text = wordText(word);
    if (!text) continue;
    if (!acc) {
      acc = text;
      prevWord = word;
      continue;
    }
    const startsWithSpace = /^\s/.test(raw);
    const prevEndsLatin = /[A-Za-z0-9]$/.test(acc);
    const nextStartsLatin = /^[A-Za-z0-9]/.test(text);
    if (!prevEndsLatin || !nextStartsLatin) {
      acc += text;
    } else if (startsWithSpace) {
      acc += ` ${text}`;
    } else {
      // 无前导空格时，判断更像 BPE 子词延续还是独立单词
      const prevRaw = prevWord ? wordText(prevWord) : "";
      const zeroGap = prevWord !== null && (Number(word.beginTime) || 0) <= (Number(prevWord.endTime) || 0) + 15;
      const singleLetterPrefix = /^[A-Za-z]$/.test(prevRaw) && /^[a-z]/.test(text);
      const upperAcronymSplit = /^[A-Z]+$/.test(prevRaw) && /^[A-Z]+$/.test(text);
      const camelSubword = /^[A-Z][a-z]+$/.test(prevRaw) && /^[A-Z]{1,3}$/.test(text);
      const lowercaseContinuation = /[a-z]$/.test(prevRaw) && /^[a-z]+$/.test(text) && zeroGap;
      if (singleLetterPrefix || upperAcronymSplit || camelSubword || lowercaseContinuation) {
        acc += text;
      } else {
        acc += ` ${text}`;
      }
    }
    prevWord = word;
  }
  return acc;
}

interface AnchoredSpan {
  charStart: number;
  charEnd: number;
  spanEnd: number;
}

/**
 * 把 ASR 返回的逐词 token 锚定回原始 sentence.text，
 * 切分字幕时直接截取原始 sentence.text 切片，彻底避免 BPE 子词重拼把英文单词劈开。
 */
function anchorWordSpans(sentenceText: string, words: TranscriptionWord[]): AnchoredSpan[] | null {
  if (!sentenceText || words.length === 0) return null;
  const lowerSentence = sentenceText.toLowerCase();
  const spans: AnchoredSpan[] = [];
  let cursor = 0;

  for (const word of words) {
    const token = (word.text || "").trim();
    if (!token) {
      spans.push({ charStart: cursor, charEnd: cursor, spanEnd: cursor });
      continue;
    }
    const needle = token.toLowerCase();
    const found = lowerSentence.indexOf(needle, cursor);
    // 跳距过大说明原句与 words 不一致，放弃锚定回退到智能拼接
    if (found < 0 || found - cursor > 12) return null;
    const charStart = found;
    const charEnd = found + token.length;
    let spanEnd = charEnd;
    // 把紧跟词后的标点（不含空格）归入当前词尾，防止标点落到下一行行首
    while (spanEnd < sentenceText.length && /[，。！？；：、,.!?;:）】》”’"'\])]/.test(sentenceText[spanEnd])) {
      spanEnd += 1;
    }
    spans.push({ charStart, charEnd, spanEnd });
    cursor = charEnd;
  }
  return spans;
}

function sliceChunkText(
  words: TranscriptionWord[],
  beginIndex: number,
  endIndex: number,
  sentenceText?: string,
  spans?: AnchoredSpan[] | null,
) {
  if (sentenceText && spans && spans[beginIndex] && spans[endIndex]) {
    return sentenceText.slice(spans[beginIndex].charStart, spans[endIndex].spanEnd).trim();
  }
  return joinWordTexts(words.slice(beginIndex, endIndex + 1)).trim();
}

/** 避免在同一个英文单词内部（相邻 BPE 子词）断开字幕。 */
function isInsideLatinWord(
  words: TranscriptionWord[],
  index: number,
  sentenceText?: string,
  spans?: AnchoredSpan[] | null,
) {
  if (index < 0 || index >= words.length - 1) return false;
  if (sentenceText && spans && spans[index] && spans[index + 1]) {
    if (spans[index].charEnd === spans[index + 1].charStart && spans[index].charEnd > 0) {
      const leftChar = sentenceText[spans[index].charEnd - 1];
      const rightChar = sentenceText[spans[index + 1].charStart];
      return LATIN_OR_DIGIT_RE.test(leftChar) && LATIN_OR_DIGIT_RE.test(rightChar);
    }
    return false;
  }
  const left = wordText(words[index]);
  const rightRaw = words[index + 1]?.text || "";
  const right = wordText(words[index + 1]);
  if (!left || !right || /^\s/.test(rightRaw)) return false;
  return LATIN_OR_DIGIT_RE.test(left[left.length - 1]) && LATIN_OR_DIGIT_RE.test(right[0]) && (
    (/^[A-Za-z]$/.test(left) && /^[a-z]/.test(right)) ||
    (/^[A-Z]+$/.test(left) && /^[A-Z]+$/.test(right)) ||
    (/^[A-Z][a-z]+$/.test(left) && /^[A-Z]{1,3}$/.test(right))
  );
}

function sentenceCue(sentence: TranscriptionSentence): Omit<SubtitleCue, "index"> | null {
  const text = sentence.text.trim();
  if (!text) return null;
  return {
    beginMs: Math.max(0, Number(sentence.beginTime) || 0),
    endMs: Math.max(0, Number(sentence.endTime) || 0),
    text,
    speakerId: speakerIdOf(sentence),
  };
}

function cueFromWords(
  words: TranscriptionWord[],
  beginIndex: number,
  endIndex: number,
  speakerId?: string,
  sentenceText?: string,
  spans?: AnchoredSpan[] | null,
): Omit<SubtitleCue, "index"> | null {
  const text = sliceChunkText(words, beginIndex, endIndex, sentenceText, spans);
  if (!text) return null;
  const first = words[beginIndex];
  const last = words[endIndex];
  return {
    beginMs: Math.max(0, Number(first?.beginTime) || 0),
    endMs: Math.max(0, Number(last?.endTime) || 0),
    text,
    speakerId,
  };
}

function acousticBreakBonus(words: TranscriptionWord[], index: number): number {
  const gap = Math.max(0, (Number(words[index + 1]?.beginTime) || 0) - (Number(words[index]?.endTime) || 0));
  if (gap >= PAUSE_SPLIT_GAP_MS) {
    return -58 - Math.min(34, (gap - PAUSE_SPLIT_GAP_MS) / 15);
  }
  if (gap >= MICRO_PAUSE_GAP_MS) {
    return -28 - (gap - MICRO_PAUSE_GAP_MS) / 8;
  }
  if (gap >= 40) return -8;
  return 0;
}

/**
 * 全局动态规划字幕断句：
 * 综合标点、真实语音停顿、Intl.Segmenter 中英文词边界、口语语气词/修饰语防拆规则与行长均衡度，
 * 彻底避免无停顿时硬塞满上限导致的词语/短语拦腰截断（如「格式 | 转换工具」「同时跑 | 代码」）。
 */
function splitWords(
  words: TranscriptionWord[],
  beginIndex: number,
  endIndex: number,
  maxWidth: number,
  speakerId?: string,
  sentenceText?: string,
  spans?: AnchoredSpan[] | null,
): Omit<SubtitleCue, "index">[] {
  if (beginIndex > endIndex) return [];
  const fullText = sliceChunkText(words, beginIndex, endIndex, sentenceText, spans);
  const fullWidth = textWidth(fullText);
  if (fullWidth <= maxWidth || beginIndex === endIndex) {
    const cue = cueFromWords(words, beginIndex, endIndex, speakerId, sentenceText, spans);
    return cue ? [cue] : [];
  }

  const count = endIndex - beginIndex + 1;
  const wordBoundaries = computeWordBoundaries(sentenceText && spans ? sentenceText : fullText);
  const lineEstimate = Math.max(2, Math.ceil(fullWidth / maxWidth));
  const idealWidth =
    fullWidth <= maxWidth * 1.85
      ? fullWidth / 2
      : Math.min(maxWidth * 0.82, fullWidth / lineEstimate);

  // 预计算每个词边界的切分代价（基于中英文词边界、标点、停顿与口语结构）
  const breakCost = new Array<number>(count).fill(0);
  for (let offset = 0; offset < count - 1; offset += 1) {
    const idx = beginIndex + offset;
    if (isInsideLatinWord(words, idx, sentenceText, spans)) {
      breakCost[offset] = Number.POSITIVE_INFINITY;
      continue;
    }
    const leftSampleStart = Math.max(beginIndex, idx - 5);
    const rightSampleEnd = Math.min(endIndex, idx + 5);
    const leftSample = sliceChunkText(words, leftSampleStart, idx, sentenceText, spans);
    const rightSample = sliceChunkText(words, idx + 1, rightSampleEnd, sentenceText, spans);

    let onWordBoundary = true;
    if (sentenceText && spans && spans[idx] && spans[idx + 1]) {
      const boundaryPos = spans[idx].spanEnd;
      const nextStart = spans[idx + 1].charStart;
      onWordBoundary =
        boundaryPos !== nextStart ||
        wordBoundaries.has(boundaryPos) ||
        /\s/.test(sentenceText[boundaryPos] || "");
    } else {
      const prefix = sliceChunkText(words, beginIndex, idx, sentenceText, spans);
      onWordBoundary = wordBoundaries.has(prefix.length);
    }

    breakCost[offset] =
      linguisticBreakCost(leftSample, rightSample, onWordBoundary) +
      acousticBreakBonus(words, idx);
  }

  // dp[i] = 将 words[beginIndex + i .. endIndex] 拆成若干字幕行的最小总代价
  const dp = new Array<number>(count + 1).fill(Number.POSITIVE_INFINITY);
  const nextBreak = new Array<number>(count + 1).fill(count);
  dp[count] = 0;

  for (let start = count - 1; start >= 0; start -= 1) {
    for (let end = start; end < count; end += 1) {
      const text = sliceChunkText(words, beginIndex + start, beginIndex + end, sentenceText, spans);
      const width = textWidth(text);
      if (end > start && width > maxWidth) break;

      const isLast = end === count - 1;
      const boundaryPenalty = isLast ? 0 : breakCost[end];
      if (!Number.isFinite(boundaryPenalty)) continue;

      let lineCost = 45;
      if (width < 4 && !STRONG_PUNCT_RE.test(text)) {
        lineCost += 58;
      } else if (width < 6 && isLast && count > 6 && !STRONG_PUNCT_RE.test(text)) {
        lineCost += 24;
      }
      const balancePenalty = ((width - idealWidth) / maxWidth) ** 2 * 44;

      const total = lineCost + balancePenalty + boundaryPenalty + dp[end + 1];
      if (total < dp[start]) {
        dp[start] = total;
        nextBreak[start] = end + 1;
      }
    }

    // 极端保护：单个超长词或全被英文边界锁死时，强制推进至少 1 个词防止死循环
    if (!Number.isFinite(dp[start])) {
      let fallbackEnd = start;
      while (fallbackEnd < count - 1 && isInsideLatinWord(words, beginIndex + fallbackEnd, sentenceText, spans)) {
        fallbackEnd += 1;
      }
      dp[start] = 1000 + dp[fallbackEnd + 1];
      nextBreak[start] = fallbackEnd + 1;
    }
  }

  const cues: Omit<SubtitleCue, "index">[] = [];
  for (let cursor = 0; cursor < count; ) {
    const next = Math.max(cursor + 1, nextBreak[cursor]);
    const cue = cueFromWords(words, beginIndex + cursor, beginIndex + next - 1, speakerId, sentenceText, spans);
    if (cue) cues.push(cue);
    cursor = next;
  }
  return cues;
}

interface DraftCue extends Omit<SubtitleCue, "index"> {
  /** 是否来自超长分句的二次拆行；拆行片段不与相邻完整分句跨逗号拼接，防止偷拼下一句开头。 */
  fromSplit?: boolean;
}

/** 先按分句标点（逗号、句号、问号、感叹号、分号、冒号）把长句切成自然分句，再仅对超宽分句做动态规划断行。 */
function splitWordClauses(
  words: TranscriptionWord[],
  sentenceText?: string,
  spans?: AnchoredSpan[] | null,
): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  let start = 0;
  for (let i = 0; i < words.length; i += 1) {
    const token = sliceChunkText(words, i, i, sentenceText, spans);
    if (CLAUSE_SPLIT_PUNCT_RE.test(token)) {
      ranges.push([start, i]);
      start = i + 1;
    }
  }
  if (start < words.length) {
    ranges.push([start, words.length - 1]);
  }
  return ranges;
}

/**
 * 把多字纯中文 BPE token（如「单一」「是一个」）按字符数线性拆成单字时间片，
 * 让断句能看见被 BPE 跨词合并遮住的真实中文词边界（如「清单 | 一边」「像是 | 一个」）。
 * 英文/数字/混排 token 保持原样，且保留原 token 之间的真实停顿间隔与末尾标点。
 */
function expandCjkTokens(words: TranscriptionWord[]): TranscriptionWord[] {
  const expanded: TranscriptionWord[] = [];
  for (const word of words) {
    const raw = word.text || "";
    const trimmed = raw.trim();
    const chars = Array.from(trimmed);
    const allCjk = chars.length > 1 && chars.every((ch) => CJK_CHAR_RE.test(ch));
    if (!allCjk) {
      expanded.push(word);
      continue;
    }
    const begin = Math.max(0, Number(word.beginTime) || 0);
    const end = Math.max(begin, Number(word.endTime) || begin);
    const span = end - begin;
    for (let i = 0; i < chars.length; i += 1) {
      const charBegin = Math.round(begin + (span * i) / chars.length);
      const charEnd = Math.round(begin + (span * (i + 1)) / chars.length);
      expanded.push({
        beginTime: charBegin,
        endTime: charEnd,
        text: chars[i],
        punctuation: i === chars.length - 1 ? word.punctuation : undefined,
      });
    }
  }
  return expanded;
}

function cuesFromSentence(sentence: TranscriptionSentence, maxWidth: number): DraftCue[] {
  const base = sentenceCue(sentence);
  if (!base) return [];
  if (textWidth(base.text) <= maxWidth) return [base];
  const rawWords = sentence.words.filter((word) => word.text && word.beginTime !== undefined && word.endTime !== undefined);
  if (rawWords.length === 0) return [base];
  const words = expandCjkTokens(rawWords);
  const spans = anchorWordSpans(sentence.text, words);
  const clauses = splitWordClauses(words, sentence.text, spans);
  const cues: DraftCue[] = [];
  for (const [clauseStart, clauseEnd] of clauses) {
    const clauseText = sliceChunkText(words, clauseStart, clauseEnd, sentence.text, spans);
    if (textWidth(clauseText) <= maxWidth) {
      const cue = cueFromWords(words, clauseStart, clauseEnd, base.speakerId, sentence.text, spans);
      if (cue) cues.push(cue);
      continue;
    }
    const parts = splitWords(words, clauseStart, clauseEnd, maxWidth, base.speakerId, sentence.text, spans);
    for (const part of parts) {
      cues.push({ ...part, fromSplit: parts.length > 1 });
    }
  }
  return cues;
}

function joinMergedCueTexts(left: string, right: string) {
  if (!left) return right;
  if (!right) return left;
  return LATIN_OR_DIGIT_RE.test(left[left.length - 1]) && LATIN_OR_DIGIT_RE.test(right[0])
    ? `${left} ${right}`
    : `${left}${right}`;
}

function canMerge(a: DraftCue, b: DraftCue, maxWidth: number, mergeGapMs: number) {
  if (a.speakerId !== b.speakerId) return false;
  if (b.beginMs - a.endMs > mergeGapMs) return false;
  const trimmedA = a.text.trim();
  if (STRONG_PUNCT_RE.test(trimmedA)) return false;
  if (a.fromSplit) return false;
  const widthA = textWidth(trimmedA);
  // 超长分句拆出的首段只允许吸收前一个极短叹词/过渡词（如「哎，」），不与完整前句跨逗号拼接
  if (b.fromSplit && widthA > 4) return false;
  const widthB = textWidth(b.text.trim());
  const combinedWidth = textWidth(joinMergedCueTexts(a.text, b.text));
  if (combinedWidth > maxWidth) return false;
  if (SOFT_PUNCT_RE.test(trimmedA) && widthA > 7 && widthB > 7 && combinedWidth > maxWidth * 0.78) {
    return false;
  }
  return true;
}

function normalizeTimeline<T extends Omit<SubtitleCue, "index">>(cues: T[]) {
  const sorted = cues
    .filter((cue) => cue.text.trim())
    .sort((a, b) => a.beginMs - b.beginMs || a.endMs - b.endMs);
  const normalized: (T & { index: number })[] = [];
  for (const cue of sorted) {
    const previous = normalized[normalized.length - 1];
    let beginMs = Math.max(0, Math.round(cue.beginMs));
    let endMs = Math.max(0, Math.round(cue.endMs));
    if (previous && beginMs < previous.endMs) beginMs = previous.endMs;
    if (endMs <= beginMs) endMs = beginMs + MIN_CUE_MS;
    normalized.push({
      ...cue,
      index: normalized.length + 1,
      beginMs,
      endMs,
      text: cue.text.trim(),
    });
  }
  return normalized;
}

export function buildCues(result: TranscriptionResult | null, options: BuildCueOptions = {}) {
  const transcript = result?.transcripts?.[0];
  if (!transcript) return [];
  const maxWidth = options.maxWidth || DEFAULT_SUBTITLE_MAX_WIDTH;
  const mergeGapMs = options.mergeGapMs ?? DEFAULT_MERGE_GAP_MS;
  const smartFormat = options.smartFormat !== false;
  const stripTrailingPunctuation = options.stripTrailingPunctuation ?? smartFormat;

  const raw = transcript.sentences.flatMap((sentence) => cuesFromSentence(sentence, maxWidth));

  const merged: DraftCue[] = [];
  for (const cue of raw) {
    const previous = merged[merged.length - 1];
    if (previous && canMerge(previous, cue, maxWidth, mergeGapMs)) {
      previous.endMs = Math.max(previous.endMs, cue.endMs);
      previous.text = joinMergedCueTexts(previous.text, cue.text);
      previous.fromSplit = previous.fromSplit || cue.fromSplit;
    } else {
      merged.push({ ...cue });
    }
  }

  const formatted: Omit<SubtitleCue, "index">[] = merged.map(({ fromSplit: _fromSplit, ...cue }) => ({
    ...cue,
    text: smartFormat
      ? formatTypography(cue.text, {
          stripTrailingPunctuation,
          customTerms: options.customTerms,
        })
      : cue.text,
  }));

  return normalizeTimeline(formatted);
}

/** 「识别修正」结果的字幕条目：来自文稿行原文，或未被文稿认领的识别文本。 */
export interface AlignedResultCue extends SubtitleCue {
  source: "script" | "asr";
  lineIndex?: number;
  matchRatio?: number;
}

/**
 * 把后端算好的片段（保留原文的文稿段 + 只给词范围的识别插入段）渲染成字幕：
 * 文稿段直接使用；识别段复用 splitWords 按词范围生成实际文本与时间。
 */
export function cuesFromOptimizedSegments(
  segments: OptimizedSegment[],
  words: TranscriptionWord[],
  options: BuildCueOptions = {},
): AlignedResultCue[] {
  const maxWidth = options.maxWidth || DEFAULT_SUBTITLE_MAX_WIDTH;
  const smartFormat = options.smartFormat !== false;
  const stripTrailingPunctuation = options.stripTrailingPunctuation ?? smartFormat;
  const raw: Omit<AlignedResultCue, "index">[] = [];
  for (const segment of segments) {
    if (segment.source === "script") {
      raw.push({
        beginMs: segment.beginMs,
        endMs: segment.endMs,
        text: segment.text,
        source: "script",
        lineIndex: segment.lineIndex,
        matchRatio: segment.matchRatio,
      });
      continue;
    }
    for (const cue of splitWords(words, segment.wordBegin, segment.wordEnd, maxWidth)) {
      raw.push({
        ...cue,
        text: smartFormat
          ? formatTypography(cue.text, {
              stripTrailingPunctuation,
              customTerms: options.customTerms,
            })
          : cue.text,
        source: "asr",
      });
    }
  }
  return normalizeTimeline(raw);
}

/** 低于该匹配率的对齐行视为与音频不符，编辑器中黄色标注。 */
export const LOW_MATCH_THRESHOLD = 0.6;

export interface CueBadge {
  tone: "warn" | "accent";
  label: string;
  title?: string;
}

/** 字幕编辑器的工作副本条目：稳定 id 供 React key / 拖拽定位，badge 保留来源标注。 */
export interface EditableCue {
  id: string;
  beginMs: number;
  endMs: number;
  text: string;
  speakerId?: string;
  badge?: CueBadge;
}

let cueIdSeed = 0;
export function newCueId() {
  cueIdSeed += 1;
  return `cue-${Date.now().toString(36)}-${cueIdSeed}`;
}

export function editableFromCues(cues: SubtitleCue[]): EditableCue[] {
  return cues.map((cue) => ({
    id: newCueId(),
    beginMs: cue.beginMs,
    endMs: cue.endMs,
    text: cueText(cue),
  }));
}

export function editableFromAlignedLines(lines: AlignedLine[]): EditableCue[] {
  return lines
    .filter((line) => line.text.trim())
    .map((line) => {
      const low = line.matchRatio < LOW_MATCH_THRESHOLD || line.interpolated;
      return {
        id: newCueId(),
        beginMs: line.beginMs,
        endMs: line.endMs,
        text: line.text,
        badge: low
          ? {
              tone: "warn" as const,
              label: line.interpolated ? t("transcription.align.badgeEstimated") : `${Math.round(line.matchRatio * 100)}%`,
              title: t("transcription.align.badgeLowMatchTitle"),
            }
          : undefined,
      };
    });
}

export function editableFromAlignedResultCues(cues: AlignedResultCue[]): EditableCue[] {
  return cues.map((cue) => ({
    id: newCueId(),
    beginMs: cue.beginMs,
    endMs: cue.endMs,
    text: cue.text,
    badge:
      cue.source === "asr"
        ? {
            tone: "accent" as const,
            label: t("transcription.align.badgeAsr"),
            title: t("transcription.align.badgeAsrTitle"),
          }
        : undefined,
  }));
}

/** AI 优化后对齐回逐字时间戳的字幕行：保留毫秒级起止时间，不叠多余警示角标。 */
export function editableFromOptimizedLines(lines: AlignedLine[]): EditableCue[] {
  return lines
    .filter((line) => line.text.trim())
    .map((line) => ({
      id: newCueId(),
      beginMs: line.beginMs,
      endMs: line.endMs,
      text: line.text.trim(),
    }));
}

export function hasWordTimestamps(result: TranscriptionResult | null): boolean {
  const sentences = result?.transcripts?.[0]?.sentences;
  if (!sentences?.length) return false;
  return sentences.some((sentence) =>
    (sentence.words || []).some((word) => Boolean(word.text?.trim()) && word.beginTime !== undefined && word.endTime !== undefined),
  );
}

const PAUSE_ANNOTATION_GAP_MS = 220;

/**
 * 将转写结果整理为带 `[停顿]` 提示的文本，供在线大模型做语义断句：
 * 结合 ASR 词间真实停顿与音频波形检出的低能量停顿区间，在最近的合法词边界插入 `[停顿]`。
 */
export function buildPauseAnnotatedTranscript(
  result: TranscriptionResult | null,
  audioPauses: ReadonlyArray<{ beginMs: number; endMs: number }> = [],
): string {
  const sentences = result?.transcripts?.[0]?.sentences;
  if (!sentences?.length) return "";

  const parts: string[] = [];
  for (let sIdx = 0; sIdx < sentences.length; sIdx += 1) {
    const sentence = sentences[sIdx];
    const rawWords = (sentence.words || []).filter(
      (word) => word.text && word.beginTime !== undefined && word.endTime !== undefined,
    );
    if (rawWords.length === 0) {
      const text = sentence.text.trim();
      if (text) parts.push(text);
      continue;
    }

    const words = expandCjkTokens(rawWords);
    const spans = anchorWordSpans(sentence.text, words);
    const pauseIndices = new Set<number>();

    // 1. ASR 自带的词间停顿
    for (let i = 0; i < words.length - 1; i += 1) {
      if (isInsideLatinWord(words, i, sentence.text, spans)) continue;
      const gap = (Number(words[i + 1].beginTime) || 0) - (Number(words[i].endTime) || 0);
      if (gap >= PAUSE_ANNOTATION_GAP_MS) {
        pauseIndices.add(i);
      }
    }

    // 2. 音频波形检出的真实停顿：每个停顿只吸附到句内最近的合法词边界一次
    const sentBegin = Number(words[0].beginTime) || 0;
    const sentEnd = Number(words[words.length - 1].endTime) || 0;
    for (const pause of audioPauses) {
      const mid = (pause.beginMs + pause.endMs) / 2;
      if (mid <= sentBegin + 80 || mid >= sentEnd - 80) continue;
      let bestIndex = -1;
      let bestDist = Number.POSITIVE_INFINITY;
      for (let i = 0; i < words.length - 1; i += 1) {
        if (isInsideLatinWord(words, i, sentence.text, spans)) continue;
        const boundaryMs = ((Number(words[i].endTime) || 0) + (Number(words[i + 1].beginTime) || 0)) / 2;
        const dist = Math.abs(boundaryMs - mid);
        if (dist < bestDist) {
          bestDist = dist;
          bestIndex = i;
        }
      }
      if (bestIndex >= 0 && bestDist <= 350) {
        pauseIndices.add(bestIndex);
      }
    }

    // 按标记切片拼装，已有强标点时不重复插入 [停顿]
    const sortedBreaks = Array.from(pauseIndices).sort((a, b) => a - b);
    let cursor = 0;
    let built = "";
    for (const breakIdx of sortedBreaks) {
      const piece = sliceChunkText(words, cursor, breakIdx, sentence.text, spans);
      if (!piece) continue;
      if (!built) {
        built = piece;
      } else if (STRONG_PUNCT_RE.test(built)) {
        built = `${built}${piece}`;
      } else {
        built = `${built} [停顿] ${piece}`;
      }
      cursor = breakIdx + 1;
    }
    if (cursor < words.length) {
      const tail = sliceChunkText(words, cursor, words.length - 1, sentence.text, spans);
      if (tail) {
        built = !built
          ? tail
          : STRONG_PUNCT_RE.test(built)
            ? `${built}${tail}`
            : `${built} [停顿] ${tail}`;
      }
    }
    if (built) parts.push(built);
  }

  return parts.join("\n").trim();
}

function sortedCues(cues: EditableCue[]): SubtitleCue[] {
  return cues
    .filter((cue) => cue.text.trim())
    .slice()
    .sort((a, b) => a.beginMs - b.beginMs || a.endMs - b.endMs)
    .map((cue, index) => ({
      index: index + 1,
      beginMs: cue.beginMs,
      endMs: cue.endMs,
      text: cue.text.trim(),
    }));
}

export function editableToSrt(cues: EditableCue[]) {
  return toSrt(sortedCues(cues));
}

export function editableToVtt(cues: EditableCue[]) {
  const list = sortedCues(cues);
  const body = list
    .map((cue) => `${formatVttTime(cue.beginMs)} --> ${formatVttTime(cue.endMs)}\n${cueText(cue)}`)
    .join("\n\n");
  return `WEBVTT\n\n${body}\n`;
}

export function editableToLrc(cues: EditableCue[]) {
  return sortedCues(cues)
    .map((cue) => `[${formatLrcTime(cue.beginMs)}]${cueText(cue)}`)
    .join("\n");
}

export function editablePlainText(cues: EditableCue[]) {
  return cues
    .map((cue) => cue.text.trim())
    .filter(Boolean)
    .join("\n");
}

export type ExportFormat = "srt" | "vtt" | "txt" | "lrc";

export interface ExportFormatSpec {
  key: ExportFormat;
  labelKey: MessageKey;
  readonly label: string;
  extension: string;
  filterNameKey: MessageKey;
  readonly filterName: string;
  suffix?: string;
}

export const EXPORT_FORMATS: readonly ExportFormatSpec[] = [
  {
    key: "srt",
    labelKey: "transcription.export.format.srt",
    get label() { return t(this.labelKey); },
    extension: "srt",
    filterNameKey: "transcription.export.filter.srt",
    get filterName() { return t(this.filterNameKey); },
  },
  {
    key: "vtt",
    labelKey: "transcription.export.format.vtt",
    get label() { return t(this.labelKey); },
    extension: "vtt",
    filterNameKey: "transcription.export.filter.vtt",
    get filterName() { return t(this.filterNameKey); },
  },
  {
    key: "txt",
    labelKey: "transcription.export.format.txt",
    get label() { return t(this.labelKey); },
    extension: "txt",
    filterNameKey: "transcription.export.filter.txt",
    get filterName() { return t(this.filterNameKey); },
  },
  {
    key: "lrc",
    labelKey: "transcription.export.format.lrc",
    get label() { return t(this.labelKey); },
    extension: "lrc",
    filterNameKey: "transcription.export.filter.lrc",
    get filterName() { return t(this.filterNameKey); },
  },
];

export function formatExportContent(format: ExportFormat, cues: EditableCue[], plainOverride?: string) {
  switch (format) {
    case "srt":
      return editableToSrt(cues);
    case "vtt":
      return editableToVtt(cues);
    case "txt":
      return plainOverride !== undefined ? plainOverride : editablePlainText(cues);
    case "lrc":
      return editableToLrc(cues);
  }
}

/** `mm:ss.mmm`（超过 1 小时为 `h:mm:ss.mmm`）——编辑器展示/输入用的短时间格式。 */
export function formatClock(ms: number) {
  const value = Math.max(0, Math.round(ms));
  const hours = Math.floor(value / 3_600_000);
  const minutes = Math.floor((value % 3_600_000) / 60_000);
  const seconds = Math.floor((value % 60_000) / 1000);
  const milliseconds = value % 1000;
  const tail = `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}.${String(milliseconds).padStart(3, "0")}`;
  return hours > 0 ? `${hours}:${tail}` : tail;
}

function formatLrcTime(ms: number) {
  const value = Math.max(0, Math.round(ms));
  const minutes = Math.floor(value / 60_000);
  const seconds = Math.floor((value % 60_000) / 1000);
  const centis = Math.floor((value % 1000) / 10);
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}.${String(centis).padStart(2, "0")}`;
}

/** 解析 `formatClock` 及常见变体（`ss.mmm`、`mm:ss`、逗号毫秒）；非法输入返回 null。 */
export function parseClock(text: string): number | null {
  const trimmed = text.trim().replace(",", ".");
  if (!trimmed) return null;
  const parts = trimmed.split(":");
  if (parts.length > 3) return null;
  let seconds = 0;
  let scale = 1;
  for (let i = parts.length - 1; i >= 0; i -= 1) {
    const part = parts[i].trim();
    if (!part || !/^\d+(\.\d+)?$/.test(part)) return null;
    seconds += Number(part) * scale;
    scale *= 60;
  }
  if (!Number.isFinite(seconds)) return null;
  return Math.max(0, Math.round(seconds * 1000));
}

export function formatSrtTime(ms: number) {
  const value = Math.max(0, Math.round(ms));
  const hours = Math.floor(value / 3_600_000);
  const minutes = Math.floor((value % 3_600_000) / 60_000);
  const seconds = Math.floor((value % 60_000) / 1000);
  const milliseconds = value % 1000;
  return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")},${String(milliseconds).padStart(3, "0")}`;
}

export function formatVttTime(ms: number) {
  return formatSrtTime(ms).replace(",", ".");
}

export function cueText(cue: SubtitleCue) {
  return cue.speakerId ? t("transcription.speakerLine", { speaker: cue.speakerId, text: cue.text }) : cue.text;
}

export function toSrt(cues: SubtitleCue[]) {
  return `${cues
    .map((cue, index) => [
      String(index + 1),
      `${formatSrtTime(cue.beginMs)} --> ${formatSrtTime(cue.endMs)}`,
      cueText(cue),
    ].join("\r\n"))
    .join("\r\n\r\n")}\r\n`;
}

/** 带说话人的文稿：同一说话人连续的句子合成一段，没有说话人信息时同 `plainText`。 */
export function speakerText(
  result: TranscriptionResult | null,
  options: { smartFormat?: boolean; customTerms?: readonly string[] } = {},
) {
  const sentences = (result?.transcripts || []).flatMap((transcript) => transcript.sentences);
  if (!sentences.some((sentence) => speakerIdOf(sentence) !== undefined)) return plainText(result, options);
  const paragraphs: { speaker: string | undefined; text: string }[] = [];
  for (const sentence of sentences) {
    const speaker = speakerIdOf(sentence);
    const last = paragraphs[paragraphs.length - 1];
    if (last && last.speaker === speaker) last.text += sentence.text;
    else paragraphs.push({ speaker, text: sentence.text });
  }
  return paragraphs
    .map(({ speaker, text }) => {
      const formatted = options.smartFormat
        ? formatTypography(text, { stripTrailingPunctuation: false, customTerms: options.customTerms })
        : text;
      return speaker === undefined ? formatted : t("transcription.speakerLine", { speaker, text: formatted });
    })
    .join("\n\n");
}

/**
 * 解析本地 `.srt` / `.vtt` 字幕文本为可编辑条目，供「字幕工具 → 字幕编辑」直接导入精修。
 */
export function parseSubtitleText(content: string): EditableCue[] {
  const normalized = content.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  const blocks = normalized.split(/\n{2,}/);
  const cues: EditableCue[] = [];
  let seq = 1;

  for (const rawBlock of blocks) {
    const lines = rawBlock
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
    if (lines.length === 0) continue;
    if (/^WEBVTT\b/i.test(lines[0]) || /^NOTE\b/i.test(lines[0])) continue;

    const arrowIdx = lines.findIndex((line) => line.includes("-->"));
    if (arrowIdx < 0) continue;
    const timingLine = lines[arrowIdx];
    const match = timingLine.match(/(\d{1,2}:\d{2}(?::\d{2})?[,.]\d{1,3})\s*-->\s*(\d{1,2}:\d{2}(?::\d{2})?[,.]\d{1,3})/);
    if (!match) continue;

    const beginMs = parseClock(match[1]);
    const endMs = parseClock(match[2]);
    if (beginMs === null || endMs === null) continue;

    const text = lines.slice(arrowIdx + 1).join("\n").trim();
    if (!text) continue;

    cues.push({
      id: `imp-${seq}`,
      beginMs,
      endMs: Math.max(beginMs + MIN_CUE_MS, endMs),
      text,
    });
    seq += 1;
  }

  return cues;
}

/** 整体平移字幕时间轴（毫秒），自动保证开始时间不小于 0 且每条时长不少于最小时长。 */
export function shiftCuesTiming(cues: readonly EditableCue[], deltaMs: number): EditableCue[] {
  if (!deltaMs || cues.length === 0) return [...cues];
  return cues.map((cue) => {
    const beginMs = Math.max(0, Math.round(cue.beginMs + deltaMs));
    const endMs = Math.max(beginMs + MIN_CUE_MS, Math.round(cue.endMs + deltaMs));
    return { ...cue, beginMs, endMs };
  });
}

/** 对已导入的字幕逐条应用智能排版（中英空格、常见词大小写、去行尾弱标点）。 */
export function formatEditableCues(
  cues: readonly EditableCue[],
  options: { stripTrailingPunctuation?: boolean; customTerms?: readonly string[] } = {},
): EditableCue[] {
  return cues.map((cue) => ({
    ...cue,
    text: formatTypography(cue.text, {
      stripTrailingPunctuation: options.stripTrailingPunctuation ?? true,
      customTerms: options.customTerms,
    }),
  }));
}

export function plainText(
  result: TranscriptionResult | null,
  options: { smartFormat?: boolean; customTerms?: readonly string[] } = {},
) {
  return (result?.transcripts || [])
    .map((transcript) => {
      const raw = transcript.text || transcript.sentences.map((sentence) => sentence.text).join("");
      return options.smartFormat
        ? formatTypography(raw, { stripTrailingPunctuation: false, customTerms: options.customTerms })
        : raw;
    })
    .filter(Boolean)
    .join("\n\n");
}
