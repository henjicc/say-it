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
const MIN_CUE_MS = 300;
const PUNCTUATION_RE = /[，。！？；：、,.!?;:]$/;
const TRAILING_SOFT_PUNCT_RE = /[，,。．、；;]+$/;
const CJK_CHAR_RE = /[\u3400-\u9fff\uF900-\uFAFF]/;
const LATIN_OR_DIGIT_RE = /[A-Za-z0-9]/;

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
  claude: "Claude",
  github: "GitHub",
  gitlab: "GitLab",
  vscode: "VS Code",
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

  // 如果整段能拆成均匀的两行，优先靠近中点附近断句，避免留下 2~3 字孤立短尾行
  const idealTarget = fullWidth <= maxWidth * 1.8 ? fullWidth / 2 : maxWidth * 0.85;

  let bestPunctuation = -1;
  let bestPunctuationScore = Number.POSITIVE_INFINITY;
  for (let i = beginIndex; i < endIndex; i += 1) {
    if (isInsideLatinWord(words, i, sentenceText, spans)) continue;
    const leftText = sliceChunkText(words, beginIndex, i, sentenceText, spans);
    const width = textWidth(leftText);
    if (width > maxWidth) break;
    if (!PUNCTUATION_RE.test(leftText)) continue;
    const score = Math.abs(width - idealTarget);
    if (score < bestPunctuationScore) {
      bestPunctuation = i;
      bestPunctuationScore = score;
    }
  }

  let splitIndex = bestPunctuation;

  // 其次优先选明显停顿间隙（>= 280ms）
  if (splitIndex < 0) {
    let bestPause = -1;
    let bestPauseScore = Number.NEGATIVE_INFINITY;
    for (let i = beginIndex; i < endIndex; i += 1) {
      if (isInsideLatinWord(words, i, sentenceText, spans)) continue;
      const leftText = sliceChunkText(words, beginIndex, i, sentenceText, spans);
      const width = textWidth(leftText);
      if (width > maxWidth) break;
      const gap = Math.max(0, (Number(words[i + 1]?.beginTime) || 0) - (Number(words[i]?.endTime) || 0));
      if (gap < PAUSE_SPLIT_GAP_MS) continue;
      const score = gap - Math.abs(width - idealTarget) * 18;
      if (score > bestPauseScore) {
        bestPauseScore = score;
        bestPause = i;
      }
    }
    splitIndex = bestPause;
  }

  // 再退回到最大停顿处，仍绝不劈开英文单词
  if (splitIndex < 0) {
    let bestGap = -1;
    for (let i = beginIndex; i < endIndex; i += 1) {
      if (isInsideLatinWord(words, i, sentenceText, spans)) continue;
      const leftText = sliceChunkText(words, beginIndex, i, sentenceText, spans);
      if (textWidth(leftText) > maxWidth) break;
      const gap = Math.max(0, (Number(words[i + 1]?.beginTime) || 0) - (Number(words[i]?.endTime) || 0));
      if (gap >= bestGap) {
        bestGap = gap;
        splitIndex = i;
      }
    }
  }

  if (splitIndex < beginIndex) {
    splitIndex = beginIndex;
    for (let i = beginIndex; i < endIndex; i += 1) {
      if (isInsideLatinWord(words, i, sentenceText, spans)) continue;
      const leftText = sliceChunkText(words, beginIndex, i, sentenceText, spans);
      if (textWidth(leftText) > maxWidth) break;
      splitIndex = i;
    }
  }

  return [
    ...splitWords(words, beginIndex, splitIndex, maxWidth, speakerId, sentenceText, spans),
    ...splitWords(words, splitIndex + 1, endIndex, maxWidth, speakerId, sentenceText, spans),
  ];
}

function cuesFromSentence(sentence: TranscriptionSentence, maxWidth: number) {
  const base = sentenceCue(sentence);
  if (!base) return [];
  if (textWidth(base.text) <= maxWidth) return [base];
  const words = sentence.words.filter((word) => word.text && word.beginTime !== undefined && word.endTime !== undefined);
  if (words.length === 0) return [base];
  const spans = anchorWordSpans(sentence.text, words);
  return splitWords(words, 0, words.length - 1, maxWidth, base.speakerId, sentence.text, spans);
}

function joinMergedCueTexts(left: string, right: string) {
  if (!left) return right;
  if (!right) return left;
  return LATIN_OR_DIGIT_RE.test(left[left.length - 1]) && LATIN_OR_DIGIT_RE.test(right[0])
    ? `${left} ${right}`
    : `${left}${right}`;
}

function canMerge(a: Omit<SubtitleCue, "index">, b: Omit<SubtitleCue, "index">, maxWidth: number, mergeGapMs: number) {
  if (a.speakerId !== b.speakerId) return false;
  if (b.beginMs - a.endMs > mergeGapMs) return false;
  if (/[。！？!?]$/.test(a.text.trim())) return false;
  return textWidth(joinMergedCueTexts(a.text, b.text)) <= maxWidth;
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

  const merged: Omit<SubtitleCue, "index">[] = [];
  for (const cue of raw) {
    const previous = merged[merged.length - 1];
    if (previous && canMerge(previous, cue, maxWidth, mergeGapMs)) {
      previous.endMs = Math.max(previous.endMs, cue.endMs);
      previous.text = joinMergedCueTexts(previous.text, cue.text);
    } else {
      merged.push({ ...cue });
    }
  }

  const formatted = smartFormat
    ? merged.map((cue) => ({
        ...cue,
        text: formatTypography(cue.text, {
          stripTrailingPunctuation,
          customTerms: options.customTerms,
        }),
      }))
    : merged;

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
              label: line.interpolated ? "估算" : `${Math.round(line.matchRatio * 100)}%`,
              title: "该行与音频匹配度低，时间为估算，建议核对",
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
            label: "识别",
            title: "该段内容来自识别文本：或是文稿与音频差异过大被替换，或是音频里说了但文稿没写",
          }
        : undefined,
  }));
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

export function editableToTimedText(cues: EditableCue[]) {
  return sortedCues(cues)
    .map((cue) => `[${formatShortClock(cue.beginMs)}] ${cueText(cue)}`)
    .join("\n");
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

export type ExportFormat = "srt" | "vtt" | "txt" | "timedTxt" | "lrc";

export interface ExportFormatSpec {
  key: ExportFormat;
  label: string;
  extension: string;
  filterName: string;
  suffix?: string;
}

export const EXPORT_FORMATS: readonly ExportFormatSpec[] = [
  { key: "srt", label: "SRT 字幕", extension: "srt", filterName: "SRT 字幕" },
  { key: "vtt", label: "WebVTT 字幕", extension: "vtt", filterName: "WebVTT 字幕" },
  { key: "txt", label: "纯文本", extension: "txt", filterName: "纯文本" },
  { key: "timedTxt", label: "带时间文本", extension: "txt", filterName: "带时间文本", suffix: ".时间轴" },
  { key: "lrc", label: "LRC 歌词", extension: "lrc", filterName: "LRC 时间轴" },
];

export function formatExportContent(format: ExportFormat, cues: EditableCue[], plainOverride?: string) {
  switch (format) {
    case "srt":
      return editableToSrt(cues);
    case "vtt":
      return editableToVtt(cues);
    case "txt":
      return plainOverride !== undefined ? plainOverride : editablePlainText(cues);
    case "timedTxt":
      return editableToTimedText(cues);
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

function formatShortClock(ms: number) {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return hours > 0 ? `${pad(hours)}:${pad(minutes)}:${pad(seconds)}` : `${pad(minutes)}:${pad(seconds)}`;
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
  return cue.speakerId ? `说话人 ${cue.speakerId}：${cue.text}` : cue.text;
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
      return speaker === undefined ? formatted : `说话人 ${speaker}：${formatted}`;
    })
    .join("\n\n");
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
