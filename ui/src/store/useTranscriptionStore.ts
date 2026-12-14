import { CMD, cmd, type TranscriptSummary } from "@/lib/tauri";
import { t } from "@/i18n";
import { create } from "zustand";
import type { AudioPauseRange } from "@/components/transcription/subtitle-editor/waveform";
import { DEFAULT_SUBTITLE_MAX_WIDTH, type EditableCue } from "@/features/transcription/subtitles";
import { DEFAULT_FILE_ASR_MODEL } from "@/features/asr/modelOptions";
import { notifyError } from "@/store/useToastStore";

export interface SubtitleFormatOptions {
  smartFormat: boolean;
  maxWidth: number;
  stripTrailingPunctuation: boolean;
  localRulesEnabled: boolean;
}

export const DEFAULT_SUBTITLE_FORMAT: SubtitleFormatOptions = {
  smartFormat: true,
  maxWidth: DEFAULT_SUBTITLE_MAX_WIDTH,
  stripTrailingPunctuation: true,
  localRulesEnabled: false,
};

export interface SubtitleAiOptimizePrefs {
  /** `"default"` 表示跟随默认在线大模型；否则为具体在线供应商 ID。 */
  providerId: string;
  model: string;
}

export const DEFAULT_SUBTITLE_AI_OPTIMIZE: SubtitleAiOptimizePrefs = {
  providerId: "default",
  model: "",
};

export type TranscriptionTab = "meeting" | "transcribe" | "settings";
export type TranscriptionStage = "idle" | "uploading" | "recognizing" | "completed" | "error";
export type AlignStage = TranscriptionStage | "aligning";

export interface SelectedTranscriptionFile {
  path: string;
  name: string;
  size: number;
}

export interface TranscriptionParams {
  model: string;
  languageHints: string[];
  diarizationEnabled: boolean;
  speakerCount: number | null;
}

export interface TranscriptionWord {
  beginTime: number;
  endTime: number;
  text: string;
  punctuation?: string | null;
}

export interface TranscriptionSentence {
  beginTime: number;
  endTime: number;
  text: string;
  sentenceId?: unknown;
  speakerId?: unknown;
  words: TranscriptionWord[];
}

export interface TranscriptionTranscript {
  channelId?: unknown;
  text: string;
  sentences: TranscriptionSentence[];
}

export interface TranscriptionResult {
  durationMs?: number | null;
  transcripts: TranscriptionTranscript[];
}

export interface AlignedLine {
  lineIndex: number;
  text: string;
  beginMs: number;
  endMs: number;
  matchRatio: number;
  interpolated: boolean;
}

/**
 * “识别修正”结果的一个片段：保留文稿某一行的（部分）原文，或一段未被文稿
 * 认领的音频（按词范围给出，前端负责用现有的字幕切分逻辑生成实际文本/时间）。
 */
export type OptimizedSegment =
  | {
      source: "script";
      lineIndex: number;
      text: string;
      beginMs: number;
      endMs: number;
      matchRatio: number;
    }
  | {
      source: "asr";
      wordBegin: number;
      wordEnd: number;
    };

export interface AlignOutput {
  lines: AlignedLine[];
  optimizedSegments: OptimizedSegment[];
}

export type AlignResultView = "script" | "optimized";

export interface AlignRecognitionCache {
  filePath: string;
  paramsKey: string;
  result: TranscriptionResult;
}

export interface TranscriptionEventPayload {
  jobId?: string;
  /** 任务用途，由后端登记：transcribe / align / compare / dictation。 */
  kind?: string;
  stage?: string;
  filePath?: string;
  model?: string;
  taskId?: string;
  fileUrl?: string;
  pollCount?: number;
  taskStatus?: string;
  result?: TranscriptionResult;
  message?: string;
  cancelled?: boolean;
  /** 同一文件与识别设置识别过，后端直接用了缓存的结果。 */
  cached?: boolean;
}

export const DEFAULT_TRANSCRIPTION_PARAMS: TranscriptionParams = {
  model: DEFAULT_FILE_ASR_MODEL,
  languageHints: [],
  diarizationEnabled: false,
  speakerCount: null,
};

interface TranscriptionState {
  tab: TranscriptionTab;
  selectedFile: SelectedTranscriptionFile | null;
  params: TranscriptionParams;
  subtitleFormat: SubtitleFormatOptions;
  aiOptimize: SubtitleAiOptimizePrefs;
  aiOptimizing: boolean;
  aiOptimizeError: string;
  audioPauses: AudioPauseRange[];
  stage: TranscriptionStage;
  jobId: string;
  taskId: string;
  statusText: string;
  errorMessage: string;
  result: TranscriptionResult | null;
  /** 「字幕」视图的可编辑工作副本；识别完成时从派生 cue 初始化。 */
  editorCues: EditableCue[] | null;
  saveMessage: string;
  /** 后端保存的最近一次纪要；只在属于当前识别任务时显示。 */
  summary: TranscriptSummary | null;
  alignFile: SelectedTranscriptionFile | null;
  scriptText: string;
  alignStage: AlignStage;
  alignJobId: string;
  alignStatusText: string;
  alignErrorMessage: string;
  alignedLines: AlignedLine[] | null;
  /** 两个对齐视图各自的可编辑工作副本，切换视图互不覆盖。 */
  alignEditorCues: { script: EditableCue[]; optimized: EditableCue[] } | null;
  alignResultView: AlignResultView;
  alignSaveMessage: string;
  alignRecognition: AlignRecognitionCache | null;
  setTab: (tab: TranscriptionTab) => void;
  setSelectedFile: (file: SelectedTranscriptionFile | null) => void;
  setAlignFile: (file: SelectedTranscriptionFile | null) => void;
  setScriptText: (text: string) => void;
  setParams: (params: Partial<TranscriptionParams>) => void;
  setSubtitleFormat: (patch: Partial<SubtitleFormatOptions>) => void;
  setAiOptimize: (patch: Partial<SubtitleAiOptimizePrefs>) => void;
  setAudioPauses: (pauses: AudioPauseRange[]) => void;
  replaceParams: (params: TranscriptionParams) => void;
  setRuntime: (patch: Partial<Omit<TranscriptionState, "setTab" | "setSelectedFile" | "setAlignFile" | "setScriptText" | "setParams" | "setSubtitleFormat" | "setAiOptimize" | "setAudioPauses" | "replaceParams" | "setRuntime" | "resetRuntime">>) => void;
  resetRuntime: () => void;
}

export const useTranscriptionStore = create<TranscriptionState>((set) => ({
  tab: "transcribe",
  selectedFile: null,
  params: DEFAULT_TRANSCRIPTION_PARAMS,
  subtitleFormat: DEFAULT_SUBTITLE_FORMAT,
  aiOptimize: DEFAULT_SUBTITLE_AI_OPTIMIZE,
  aiOptimizing: false,
  aiOptimizeError: "",
  audioPauses: [],
  stage: "idle",
  jobId: "",
  taskId: "",
  statusText: "",
  errorMessage: "",
  result: null,
  editorCues: null,
  saveMessage: "",
  summary: null,
  alignFile: null,
  scriptText: "",
  alignStage: "idle",
  alignJobId: "",
  alignStatusText: "",
  alignErrorMessage: "",
  alignedLines: null,
  alignEditorCues: null,
  alignResultView: "script",
  alignSaveMessage: "",
  alignRecognition: null,
  setTab: (tab) => set({ tab }),
  setSelectedFile: (selectedFile) =>
    set((state) => {
      const pathChanged = selectedFile?.path !== state.selectedFile?.path;
      if (pathChanged && state.aiOptimizing) {
        void cmd(CMD.cancelSubtitleOptimize).catch(() => undefined);
      }
      return {
        selectedFile,
        audioPauses: pathChanged ? [] : state.audioPauses,
        aiOptimizing: pathChanged ? false : state.aiOptimizing,
        aiOptimizeError: pathChanged ? "" : state.aiOptimizeError,
      };
    }),
  setAlignFile: (alignFile) => set({ alignFile }),
  setScriptText: (scriptText) => set({ scriptText }),
  setParams: (params) => set((state) => ({ params: { ...state.params, ...params } })),
  setSubtitleFormat: (patch) => set((state) => ({ subtitleFormat: { ...state.subtitleFormat, ...patch } })),
  setAiOptimize: (patch) => set((state) => ({ aiOptimize: { ...state.aiOptimize, ...patch } })),
  setAudioPauses: (audioPauses) => set({ audioPauses }),
  replaceParams: (params) => set({ params }),
  setRuntime: (patch) => set(patch),
  resetRuntime: () =>
    set({
      stage: "idle",
      jobId: "",
      taskId: "",
      statusText: "",
      errorMessage: "",
      result: null,
      editorCues: null,
      saveMessage: "",
      summary: null,
      aiOptimizing: false,
      aiOptimizeError: "",
    }),
}));

function clampWidth(value: unknown): number {
  const num = Number(value);
  if (!Number.isFinite(num)) return DEFAULT_SUBTITLE_FORMAT.maxWidth;
  return Math.max(12, Math.min(32, Math.round(num)));
}

export function hydrateTranscriptionPrefs(raw: Record<string, unknown> | undefined) {
  if (!raw || typeof raw !== "object") return;
  const format: SubtitleFormatOptions = {
    smartFormat: typeof raw.smartFormat === "boolean" ? raw.smartFormat : DEFAULT_SUBTITLE_FORMAT.smartFormat,
    maxWidth: clampWidth(raw.maxWidth),
    stripTrailingPunctuation:
      typeof raw.stripTrailingPunctuation === "boolean"
        ? raw.stripTrailingPunctuation
        : DEFAULT_SUBTITLE_FORMAT.stripTrailingPunctuation,
    localRulesEnabled:
      typeof raw.localRulesEnabled === "boolean"
        ? raw.localRulesEnabled
        : DEFAULT_SUBTITLE_FORMAT.localRulesEnabled,
  };
  const aiOptimize: SubtitleAiOptimizePrefs = {
    providerId:
      typeof raw.aiOptimizeProviderId === "string" && raw.aiOptimizeProviderId.trim()
        ? raw.aiOptimizeProviderId.trim()
        : "default",
    model: typeof raw.aiOptimizeModel === "string" ? raw.aiOptimizeModel.trim() : "",
  };
  useTranscriptionStore.setState({ subtitleFormat: format, aiOptimize });
}

const PREFS_SAVE_DEBOUNCE_MS = 300;
let prefsSaveTimer: number | null = null;
let prefsSaveQueue: Promise<void> = Promise.resolve();

/** 防抖并串行落盘转写偏好，避免拖动字数滑块时高频乱序写盘，并把保存失败反馈到状态栏。 */
export function persistTranscriptionPrefs() {
  if (prefsSaveTimer !== null) {
    window.clearTimeout(prefsSaveTimer);
  }
  prefsSaveTimer = window.setTimeout(() => {
    prefsSaveTimer = null;
    const { subtitleFormat, aiOptimize } = useTranscriptionStore.getState();
    const payload = {
      smartFormat: subtitleFormat.smartFormat,
      maxWidth: subtitleFormat.maxWidth,
      stripTrailingPunctuation: subtitleFormat.stripTrailingPunctuation,
      localRulesEnabled: subtitleFormat.localRulesEnabled,
      aiOptimizeProviderId: aiOptimize.providerId,
      aiOptimizeModel: aiOptimize.model,
    };
    prefsSaveQueue = prefsSaveQueue.then(async () => {
      try {
        await cmd(CMD.updateAppSettings, { domain: "transcription", value: payload });
      } catch (error) {
        notifyError(t("common.transcription.prefsSaveFailed", { error: String(error) }));
      }
    });
  }, PREFS_SAVE_DEBOUNCE_MS);
}
