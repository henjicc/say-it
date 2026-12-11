import { open, save } from "@tauri-apps/plugin-dialog";
import { providerReady } from "@/features/models/providerModels";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { CMD, EVT, cmd, on, type TranscriptSummary } from "@/lib/tauri";
import {
  DEFAULT_FILE_ASR_MODEL,
  supportsAlignmentTimestamps,
} from "@/features/asr/modelOptions";
import { modelInfo, timestampCapableLabels } from "@/features/asr/modelRegistry";
import {
  EXPORT_FORMATS,
  buildCues,
  buildPauseAnnotatedTranscript,
  cuesFromOptimizedSegments,
  editableFromAlignedLines,
  editableFromAlignedResultCues,
  editableFromCues,
  editableFromOptimizedLines,
  formatExportContent,
  hasWordTimestamps,
  type BuildCueOptions,
  type EditableCue,
  type ExportFormat,
} from "@/features/transcription/subtitles";
import { isMacOS } from "@/lib/platform";
import {
  SUBTITLE_LOCAL_PRESETS,
  applyLocalRulesToCues,
  resolveSubtitlePresetRules,
  type SubtitleLocalPresetId,
} from "@/features/transcription/localOptimize";
import { useCustomizationStore } from "@/store/useCustomizationStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useProviderStore, type ProviderProfile } from "@/store/useProviderStore";
import {
  persistTranscriptionPrefs,
  useTranscriptionStore,
  type AlignOutput,
  type AlignedLine,
  type SelectedTranscriptionFile,
  type SubtitleAiOptimizePrefs,
  type SubtitleFormatOptions,
  type TranscriptionEventPayload,
  type TranscriptionParams,
  type TranscriptionResult,
} from "@/store/useTranscriptionStore";
import { llmModelLabel } from "@/features/models/recommendedLlmModels";
import { notify, notifyError } from "@/store/useToastStore";
import { useUiStore } from "@/store/useUiStore";

type JobTarget = "transcribe" | "align";

let activeUnlisten: UnlistenFn | null = null;
let activeJobId = "";
let activeTarget: JobTarget = "transcribe";
let aiOptimizeRequestSeq = 0;
// 对齐流程在识别完成后才用到的上下文（本次执行捕获的文稿与缓存键）
let pendingScriptLines: string[] = [];
let pendingAlignFilePath = "";
let pendingAlignParamsKey = "";

export function transcriptionProvider(profiles: readonly ProviderProfile[], fallbackId: string, model?: string) {
  const providerId = (model && modelInfo(model)?.providerId) || fallbackId;
  return profiles.find((item) => item.id === providerId);
}

export function providerHasApiKey(model?: string) {
  const state = useProviderStore.getState();
  const profile = transcriptionProvider(state.profiles, state.effective("asr"), model);
  return Boolean(profile && providerReady(profile, "asr"));
}

export function normalizeParams(params: TranscriptionParams) {
  const model = params.model || DEFAULT_FILE_ASR_MODEL;
  return {
    model,
    languageHints: params.languageHints.filter(Boolean),
    diarizationEnabled: params.diarizationEnabled,
    speakerCount: params.diarizationEnabled ? params.speakerCount || null : null,
  };
}

export function currentCustomTerms(): string[] {
  return useCustomizationStore
    .getState()
    .prefs.hotwords.map((item) => item.text.trim())
    .filter(Boolean);
}

export function currentBuildCueOptions(): BuildCueOptions {
  const { subtitleFormat } = useTranscriptionStore.getState();
  return {
    maxWidth: subtitleFormat.maxWidth,
    smartFormat: subtitleFormat.smartFormat,
    stripTrailingPunctuation: subtitleFormat.smartFormat && subtitleFormat.stripTrailingPunctuation,
    customTerms: currentCustomTerms(),
  };
}

export function buildEditorCues(result: TranscriptionResult | null): EditableCue[] {
  const cues = editableFromCues(buildCues(result, currentBuildCueOptions()));
  const { subtitleFormat } = useTranscriptionStore.getState();
  if (!subtitleFormat.localRulesEnabled) return cues;
  return applyLocalRulesToCues(cues, useDictPrefs.getState().prefs.localRules).cues;
}

export function updateSubtitleFormat(patch: Partial<SubtitleFormatOptions>) {
  const store = useTranscriptionStore.getState();
  store.setSubtitleFormat(patch);
  persistTranscriptionPrefs();
  const { result } = useTranscriptionStore.getState();
  if (result) {
    useTranscriptionStore.getState().setRuntime({
      editorCues: buildEditorCues(result),
    });
  }
}

/** 对当前字幕立即执行本地优化（不传入 presetId 时使用全部已启用的本地规则），结果可通过 Ctrl+Z 撤销。 */
export function applyLocalOptimizeToCurrentSubtitles(presetId?: SubtitleLocalPresetId): boolean {
  const store = useTranscriptionStore.getState();
  const cues = store.editorCues;
  if (!cues || cues.length === 0) {
    notify("当前没有可优化的字幕");
    return false;
  }

  const userRules = useDictPrefs.getState().prefs.localRules;
  const rules = presetId ? resolveSubtitlePresetRules(presetId, userRules) : userRules;
  if (rules.every((rule) => !rule.enabled)) {
    notify(
      presetId === "custom-find"
        ? "暂无已启用的自定义替换规则，可在「管理本地规则」中添加"
        : "当前没有已启用的本地规则，可在「管理本地规则」中开启",
    );
    return false;
  }

  const { cues: next, changedCount, removedCount } = applyLocalRulesToCues(cues, rules);
  const label = presetId
    ? (SUBTITLE_LOCAL_PRESETS.find((item) => item.id === presetId)?.label ?? "本地优化")
    : "本地优化";

  if (changedCount === 0) {
    notify(`${label}：未发现需要清理的内容`);
    return false;
  }

  const undoHint = isMacOS ? "⌘Z 可撤销" : "Ctrl+Z 可撤销";
  const detail = removedCount > 0
    ? `调整 ${changedCount} 条（移除 ${removedCount} 条空句）`
    : `调整 ${changedCount} 条`;
  store.setRuntime({
    aiOptimizeError: "",
    editorCues: next,
  });
  notify(`${label}完成：${detail}（${undoHint}）`);
  return true;
}

export function updateAiOptimizeModel(providerId: string, model: string) {
  useTranscriptionStore.getState().setAiOptimize({
    providerId: providerId || "default",
    model: providerId === "default" ? "" : model,
  });
  useTranscriptionStore.getState().setRuntime({ aiOptimizeError: "" });
  persistTranscriptionPrefs();
}

export interface SubtitleOptimizeLlmState {
  ready: { providerId: string; model: string } | null;
  displayLabel: string;
  issue: string;
}

/**
 * 单一真源解析字幕 AI 优化可用的模型（支持本地多任务模型与在线大模型）：
 * - 选「跟随默认大模型」时严格遵循 `defaultLlmId`，不静默回退到其他供应商计费；
 * - 选定具体供应商时检查其启用状态与密钥，不可用时返回明确原因供界面提示。
 */
export function resolveSubtitleOptimizeLlmState(
  profiles: readonly ProviderProfile[],
  defaultLlmId: string,
  aiOptimize: SubtitleAiOptimizePrefs,
): SubtitleOptimizeLlmState {
  const onlineProfiles = profiles.filter((profile) => profile.enabled && profile.capabilities.includes("llm"));

  if (aiOptimize.providerId && aiOptimize.providerId !== "default") {
    const localPicked = profiles.find(
      (profile) => profile.enabled && profile.id === aiOptimize.providerId && profile.capabilities.includes("polish"),
    );
    if (localPicked) {
      return {
        ready: { providerId: localPicked.id, model: "" },
        displayLabel: localPicked.displayName,
        issue: "",
      };
    }
    const picked = onlineProfiles.find((profile) => profile.id === aiOptimize.providerId);
    if (!picked) {
      return {
        ready: null,
        displayLabel: aiOptimize.model || "所选模型已停用",
        issue: "所选模型供应商已停用，请重新选择或前往模型设置启用。",
      };
    }
    const model = aiOptimize.model || String(picked.config?.model ?? "").trim();
    const label = model ? `${picked.displayName} · ${llmModelLabel(picked, model)}` : picked.displayName;
    if (!providerReady(picked, "llm")) {
      return {
        ready: null,
        displayLabel: label,
        issue: `「${picked.displayName}」尚未配置可用密钥，请先前往模型设置填写密钥或切换其他模型。`,
      };
    }
    return { ready: { providerId: picked.id, model }, displayLabel: label, issue: "" };
  }

  const defaultProfile = onlineProfiles.find((profile) => profile.id === defaultLlmId);
  if (!defaultProfile) {
    return {
      ready: null,
      displayLabel: "未配置默认在线大模型",
      issue: "请先在模型设置中指定并配置默认在线大模型，或在此下拉中选择一个已配置密钥的在线模型。",
    };
  }
  const model = String(defaultProfile.config?.model ?? "").trim();
  const label = model
    ? `${defaultProfile.displayName} · ${llmModelLabel(defaultProfile, model)}`
    : defaultProfile.displayName;
  if (!providerReady(defaultProfile, "llm")) {
    return {
      ready: null,
      displayLabel: label,
      issue: `默认大模型「${defaultProfile.displayName}」尚未配置密钥，请先填写密钥或切换其他在线模型。`,
    };
  }
  return { ready: { providerId: defaultProfile.id, model }, displayLabel: label, issue: "" };
}

export function cancelSubtitleOptimize() {
  aiOptimizeRequestSeq += 1;
  const store = useTranscriptionStore.getState();
  if (store.aiOptimizing) {
    store.setRuntime({ aiOptimizing: false });
    notify("已取消 AI 优化");
  }
  void cmd(CMD.cancelSubtitleOptimize).catch(() => undefined);
}

export async function optimizeCurrentSubtitles(): Promise<boolean> {
  const store = useTranscriptionStore.getState();
  if (store.aiOptimizing) return false;
  const targetResult = store.result;
  const targetFilePath = store.selectedFile?.path ?? "";
  if (!targetResult) {
    notifyError("请先完成录音转写后再执行 AI 优化");
    return false;
  }
  if (!hasWordTimestamps(targetResult)) {
    notifyError("当前转写结果不包含逐字时间戳，请切换带时间戳的识别模型");
    return false;
  }

  // 在任何 await 之前先加锁并签发请求序号，彻底杜绝快速双击重入与旧请求串扰
  const reqSeq = ++aiOptimizeRequestSeq;
  store.setRuntime({
    aiOptimizing: true,
    aiOptimizeError: "",
  });

  try {
    if (useProviderStore.getState().profiles.length === 0) {
      await useProviderStore.getState().load();
    }
    if (reqSeq !== aiOptimizeRequestSeq) return false;

    const providerStore = useProviderStore.getState();
    const latest = useTranscriptionStore.getState();
    const llmState = resolveSubtitleOptimizeLlmState(
      providerStore.profiles,
      providerStore.defaults.llm,
      latest.aiOptimize,
    );
    if (!llmState.ready) {
      latest.setRuntime({ aiOptimizing: false, aiOptimizeError: "" });
      notifyError(llmState.issue);
      return false;
    }

    const words = flattenWords(targetResult);
    const annotatedText = buildPauseAnnotatedTranscript(targetResult, latest.audioPauses);
    const { subtitleFormat } = latest;

    const lines = await cmd<AlignedLine[]>(CMD.optimizeSubtitles, {
      words,
      annotatedText,
      maxWidth: subtitleFormat.maxWidth,
      stripTrailingPunctuation: subtitleFormat.smartFormat && subtitleFormat.stripTrailingPunctuation,
      providerId: llmState.ready.providerId,
      model: llmState.ready.model || null,
    });
    if (
      reqSeq !== aiOptimizeRequestSeq ||
      useTranscriptionStore.getState().result !== targetResult ||
      (useTranscriptionStore.getState().selectedFile?.path ?? "") !== targetFilePath
    ) {
      return false;
    }
    useTranscriptionStore.getState().setRuntime({
      aiOptimizing: false,
      aiOptimizeError: "",
      editorCues: editableFromOptimizedLines(lines),
    });
    notify(isMacOS ? "AI 优化完成（⌘Z 可撤销）" : "AI 优化完成（Ctrl+Z 可撤销）");
    return true;
  } catch (error) {
    if (reqSeq !== aiOptimizeRequestSeq) return false;
    useTranscriptionStore.getState().setRuntime({
      aiOptimizing: false,
      aiOptimizeError: "",
    });
    notifyError(`AI 优化失败：${String(error)}`);
    return false;
  }
}

export function openLlmProviderSettings() {
  useUiStore.getState().openModels();
}

export async function pickScriptFile(): Promise<string | null> {
  const selected = await open({
    multiple: false,
    directory: false,
    filters: [{ name: "文稿文件", extensions: ["txt", "md", "srt", "vtt", "lrc"] }],
  });
  if (typeof selected !== "string") return null;
  const content = await cmd<string>(CMD.readTextFile, { path: selected });
  useTranscriptionStore.getState().setScriptText(content);
  return content;
}

export async function exportTranscriptionFile(
  format: ExportFormat,
  cues: EditableCue[],
  file: SelectedTranscriptionFile | null,
  options: { suffix?: string; plainOverride?: string } = {},
): Promise<string | null> {
  const spec = EXPORT_FORMATS.find((item) => item.key === format) ?? EXPORT_FORMATS[0];
  const baseName = file?.name || "转写结果";
  const dot = baseName.lastIndexOf(".");
  const stem = dot > 0 ? baseName.slice(0, dot) : baseName;
  const suffix = `${options.suffix ?? ""}${spec.suffix ?? ""}`;
  const path = await save({
    defaultPath: `${stem}${suffix}.${spec.extension}`,
    filters: [{ name: spec.filterName, extensions: [spec.extension] }],
  });
  if (!path) return null;
  const content = formatExportContent(format, cues, options.plainOverride);
  await cmd(CMD.saveTextFile, { path, content });
  return path;
}

export function splitScriptLines(text: string) {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

// 启动命令返回任务 ID 之前，后端可能已经发出事件（复用缓存时直接完成、启动即失败），先存起来。
let earlyEvents: TranscriptionEventPayload[] = [];

let activeListenToken = 0;
let startingJob = false;

function stopListening() {
  activeListenToken += 1;
  activeUnlisten?.();
  activeUnlisten = null;
  activeJobId = "";
  earlyEvents = [];
}

function dispatchJobEvent(payload: TranscriptionEventPayload) {
  if (activeTarget === "transcribe") handleTranscribeEvent(payload);
  else handleAlignEvent(payload);
}

async function listenForJob(target: JobTarget) {
  stopListening();
  const token = activeListenToken;
  activeTarget = target;
  const unlisten = await on<TranscriptionEventPayload>(EVT.transcriptionEvent, (payload) => {
    if (token !== activeListenToken || !payload.jobId) return;
    if (!activeJobId) {
      earlyEvents.push(payload);
      return;
    }
    if (payload.jobId === activeJobId) dispatchJobEvent(payload);
  });
  if (token !== activeListenToken) {
    unlisten();
    return;
  }
  activeUnlisten = unlisten;
}

/** 启动命令返回后认领任务，补上在这之前到达的事件。 */
function adoptStartedJob(jobId: string) {
  activeJobId = jobId;
  const early = earlyEvents.filter((payload) => payload.jobId === jobId);
  earlyEvents = [];
  early.forEach(dispatchJobEvent);
}

let transcribeEventCount = 0;

function handleTranscribeEvent(payload: TranscriptionEventPayload) {
  transcribeEventCount += 1;
  const store = useTranscriptionStore.getState();

  if (payload.stage === "uploading") {
    store.setRuntime({ stage: "uploading", statusText: "正在上传音视频文件…" });
    return;
  }
  if (payload.stage === "submitted") {
    store.setRuntime({
      stage: "recognizing",
      taskId: payload.taskId || "",
      statusText: "识别任务已提交，正在等待云端处理…",
    });
    return;
  }
  if (payload.stage === "polling") {
    store.setRuntime({
      stage: "recognizing",
      taskId: payload.taskId || store.taskId,
      statusText: `云端识别中${payload.pollCount ? `（第 ${payload.pollCount} 次查询）` : ""}…`,
    });
    return;
  }
  if (payload.stage === "completed") {
    cancelSubtitleOptimize();
    const result = payload.result || null;
    store.setRuntime({
      stage: "completed",
      taskId: payload.taskId || store.taskId,
      statusText: payload.cached ? "这个文件识别过，已直接使用上次的结果。" : "识别完成。",
      errorMessage: "",
      aiOptimizing: false,
      aiOptimizeError: "",
      result,
      editorCues: buildEditorCues(result),
    });
    stopListening();
    return;
  }
  if (payload.stage === "error") {
    store.setRuntime({
      stage: "error",
      statusText: payload.cancelled ? "识别已取消。" : "识别失败。",
      errorMessage: payload.message || "字幕转写失败",
    });
    stopListening();
  }
}

/**
 * 后端任务的最后事件投影。窗口重建后不依赖旧事件监听器，也能恢复进度或结果。
 *
 * 分发看后端给的 `kind`。以前靠的是 store 里的 alignJobId，而它只存在于前端内存：
 * `destroy_main_window` 后重建窗口就没了，于是文稿对齐任务（以及模型对比、file 模式
 * 听写起的任务）会被当成普通转写，整个投影到「字幕转写」页上。
 */
export function applyTranscriptionRuntime(payload: TranscriptionEventPayload) {
  const store = useTranscriptionStore.getState();
  if (!payload.jobId) return;
  const kind = payload.kind || "transcribe";
  if (kind === "align") {
    if (!store.alignJobId) store.setRuntime({ alignJobId: payload.jobId });
    handleAlignEvent(payload);
    return;
  }
  // 模型对比与 file 模式听写有自己的界面，不属于这两个页面。
  if (kind !== "transcribe") return;
  if (!store.jobId || payload.jobId === store.jobId) {
    store.setRuntime({ jobId: payload.jobId });
    handleTranscribeEvent(payload);
  }
}

/** 只接受比当前更新的纪要状态：命令响应可能晚于事件到达。 */
export function applyTranscriptSummary(summary: TranscriptSummary | null) {
  const current = useTranscriptionStore.getState().summary;
  if (!summary || (current && summary.revision < current.revision)) return;
  useTranscriptionStore.getState().setRuntime({ summary });
}

async function restoreFileForJob(
  filePath: string | undefined,
  kind: "transcribe" | "align",
  active: boolean,
): Promise<boolean> {
  const path = filePath?.trim();
  if (!path) return true;
  const store = useTranscriptionStore.getState();
  const existing = kind === "transcribe" ? store.selectedFile : store.alignFile;
  if (existing?.path === path) return true;
  try {
    const info = await cmd<SelectedTranscriptionFile>(CMD.getLocalFileInfo, { filePath: path });
    if (!info?.path) return active;
    if (kind === "transcribe") {
      useTranscriptionStore.getState().setSelectedFile(info);
    } else {
      const latest = useTranscriptionStore.getState();
      latest.setAlignFile(info);
      if (!latest.selectedFile) latest.setSelectedFile(info);
    }
    return true;
  } catch {
    // 原音视频文件已被移动或删除：已结束的历史结果不再孤立恢复，避免只剩字幕、没有音频与波形的半残界面。
    return active;
  }
}

/** 接上后端已经开始的识别任务（例如会议录音停止后），之后的进度照常经事件投影。 */
export async function adoptTranscriptionJob(jobId: string) {
  cancelSubtitleOptimize();
  await listenForJob("transcribe");
  activeJobId = jobId;
  useTranscriptionStore.getState().setRuntime({
    stage: "uploading",
    jobId,
    taskId: "",
    result: null,
    editorCues: null,
    summary: null,
    errorMessage: "",
    saveMessage: "",
    aiOptimizing: false,
    aiOptimizeError: "",
    statusText: "正在准备识别任务…",
  });
  // 监听建立前已经发出的进度由后端快照补上；快照取回期间若已收到新事件，快照就是旧的。
  const seen = transcribeEventCount;
  const jobs = await cmd<Array<{ jobId: string; stage: string; active?: boolean; payload: TranscriptionEventPayload }>>(CMD.getTranscriptionRuntime);
  const job = jobs.find((item) => item.jobId === jobId);
  if (job && transcribeEventCount === seen) {
    await restoreFileForJob(job.payload?.filePath, "transcribe", job.active ?? true);
    applyTranscriptionRuntime({ ...job.payload, jobId, kind: "transcribe", stage: job.stage });
  }
}

export async function loadTranscriptionRuntime() {
  const jobs = await cmd<Array<{ jobId: string; kind?: string; stage: string; active: boolean; payload: TranscriptionEventPayload }>>(CMD.getTranscriptionRuntime);
  // 两个页面各自恢复自己的任务：运行中的优先，若仅有已结束任务则连同原音频文件一起恢复，
  // 供窗口重建后继续播放与编辑；若原文件已失效则不恢复孤立字幕。
  for (const kind of ["transcribe", "align"] as const) {
    const mine = jobs.filter((job) => (job.kind || "transcribe") === kind);
    const current = mine.filter((job) => job.active).at(-1) || mine.at(-1);
    if (!current) continue;
    const restored = await restoreFileForJob(current.payload?.filePath, kind, current.active);
    if (!restored) continue;
    applyTranscriptionRuntime({ ...current.payload, jobId: current.jobId, kind, stage: current.stage });
  }
  applyTranscriptSummary(await cmd<TranscriptSummary | null>(CMD.getTranscriptSummary));
}

function handleAlignEvent(payload: TranscriptionEventPayload) {
  const store = useTranscriptionStore.getState();

  if (payload.stage === "uploading") {
    store.setRuntime({ alignStage: "uploading", alignStatusText: "正在上传音视频文件…" });
    return;
  }
  if (payload.stage === "submitted") {
    store.setRuntime({ alignStage: "recognizing", alignStatusText: "识别任务已提交，正在等待云端处理…" });
    return;
  }
  if (payload.stage === "polling") {
    store.setRuntime({
      alignStage: "recognizing",
      alignStatusText: `云端识别中${payload.pollCount ? `（第 ${payload.pollCount} 次查询）` : ""}…`,
    });
    return;
  }
  if (payload.stage === "completed") {
    stopListening();
    const result = payload.result || null;
    if (!result) {
      store.setRuntime({
        alignStage: "error",
        alignStatusText: "识别失败。",
        alignErrorMessage: "识别完成但缺少结果数据",
      });
      return;
    }
    // 缓存识别结果：同一文件 + 相同参数重复执行时只重新对齐，不重复上传识别
    const filePath = pendingAlignFilePath || payload.filePath || "";
    if (filePath) {
      store.setRuntime({
        alignRecognition: {
          filePath,
          paramsKey: pendingAlignParamsKey,
          result,
        },
      });
    }
    if (pendingScriptLines.length === 0) return;
    void runAlign(result, pendingScriptLines);
    return;
  }
  if (payload.stage === "error") {
    store.setRuntime({
      alignStage: "error",
      alignStatusText: payload.cancelled ? "已取消。" : "识别失败。",
      alignErrorMessage: payload.message || "字幕转写失败",
    });
    stopListening();
  }
}

function flattenWords(result: TranscriptionResult) {
  const transcript = result.transcripts?.[0];
  return (transcript?.sentences || [])
    .flatMap((sentence) => sentence.words || [])
    .map((word) => ({
      beginTime: Math.max(0, Math.round(Number(word.beginTime) || 0)),
      endTime: Math.max(0, Math.round(Number(word.endTime) || 0)),
      text: word.text || "",
      // 后端对齐忽略该字段；保留它是为了替换段的识别字幕带标点
      punctuation: word.punctuation ?? null,
    }));
}

async function runAlign(result: TranscriptionResult, scriptLines: string[]) {
  useTranscriptionStore.getState().setRuntime({ alignStage: "aligning", alignStatusText: "正在对齐文稿…" });
  try {
    const words = flattenWords(result);
    const output = await cmd<AlignOutput>(CMD.alignTranscript, { words, scriptLines });
    const optimizedCues = cuesFromOptimizedSegments(output.optimizedSegments, words, currentBuildCueOptions());
    useTranscriptionStore.getState().setRuntime({
      alignStage: "completed",
      alignedLines: output.lines,
      alignEditorCues: {
        script: editableFromAlignedLines(output.lines),
        optimized: editableFromAlignedResultCues(optimizedCues),
      },
      alignStatusText: "对齐完成。",
      alignErrorMessage: "",
    });
  } catch (error) {
    useTranscriptionStore.getState().setRuntime({
      alignStage: "error",
      alignStatusText: "对齐失败。",
      alignErrorMessage: String(error || "文稿对齐失败"),
    });
  }
}

export async function ensureProviderReady(model?: string) {
  if (useProviderStore.getState().profiles.length === 0) {
    await useProviderStore.getState().load();
  }
  return providerHasApiKey(model);
}

export function transcriptionRunning() {
  const { stage } = useTranscriptionStore.getState();
  return stage === "uploading" || stage === "recognizing";
}

export async function startTranscription() {
  const store = useTranscriptionStore.getState();
  // 再开一个会覆盖正在跟踪的任务，原任务仍在运行和计费，结果却被丢掉。
  if (startingJob || transcriptionRunning()) return;
  if (!store.selectedFile) {
    store.setRuntime({ stage: "error", statusText: "未选择文件。", errorMessage: "请先选择一个音视频文件。" });
    return;
  }
  if (store.alignStage === "uploading" || store.alignStage === "recognizing" || store.alignStage === "aligning") {
    store.setRuntime({
      stage: "error",
      statusText: "任务冲突。",
      errorMessage: "文稿对齐正在进行中，请等待完成或先取消。",
    });
    return;
  }

  startingJob = true;
  try {
    if (!(await ensureProviderReady(store.params.model || DEFAULT_FILE_ASR_MODEL))) {
      store.setRuntime({
        stage: "error",
        statusText: "缺少 API Key。",
        errorMessage: "请先填写所选识别模型的 API Key。",
      });
      return;
    }

    cancelSubtitleOptimize();
    await listenForJob("transcribe");
    useTranscriptionStore.getState().setRuntime({
      stage: "uploading",
      jobId: "",
      taskId: "",
      result: null,
      editorCues: null,
      summary: null,
      errorMessage: "",
      saveMessage: "",
      aiOptimizing: false,
      aiOptimizeError: "",
      statusText: "正在准备识别任务…",
    });

    const response = await cmd<{ jobId: string }>(CMD.transcriptionStart, {
      filePath: store.selectedFile.path,
      params: normalizeParams(store.params),
      kind: "transcribe",
    });
    useTranscriptionStore.getState().setRuntime({
      jobId: response.jobId,
      statusText: "正在上传音视频文件…",
    });
    adoptStartedJob(response.jobId);
  } catch (error) {
    stopListening();
    useTranscriptionStore.getState().setRuntime({
      stage: "error",
      statusText: "识别启动失败。",
      errorMessage: String(error || "识别启动失败"),
    });
  } finally {
    startingJob = false;
  }
}

export async function cancelTranscription() {
  const { jobId, stage } = useTranscriptionStore.getState();
  if (!jobId || (stage !== "uploading" && stage !== "recognizing")) return;
  useTranscriptionStore.getState().setRuntime({ statusText: "正在取消识别任务…" });
  try {
    await cmd(CMD.transcriptionCancel, { jobId });
  } catch (error) {
    stopListening();
    useTranscriptionStore.getState().setRuntime({
      stage: "error",
      statusText: "取消失败。",
      errorMessage: String(error || "取消失败"),
    });
  }
}

export async function startAlignment(fileOverride?: SelectedTranscriptionFile | null) {
  const store = useTranscriptionStore.getState();
  if (startingJob || store.alignStage === "uploading" || store.alignStage === "recognizing" || store.alignStage === "aligning") return;
  const file = fileOverride ?? store.alignFile ?? store.selectedFile;
  const scriptLines = splitScriptLines(store.scriptText);
  if (!file) {
    store.setRuntime({ alignStage: "error", alignStatusText: "未选择文件。", alignErrorMessage: "请先选择一个音视频文件。" });
    return;
  }
  if (store.alignFile?.path !== file.path) {
    store.setAlignFile(file);
  }
  if (scriptLines.length === 0) {
    store.setRuntime({ alignStage: "error", alignStatusText: "缺少文稿。", alignErrorMessage: "请先输入一行一句的文稿。" });
    return;
  }
  if (store.stage === "uploading" || store.stage === "recognizing") {
    store.setRuntime({
      alignStage: "error",
      alignStatusText: "任务冲突。",
      alignErrorMessage: "字幕转写正在进行中，请等待完成或先取消。",
    });
    return;
  }

  startingJob = true;
  try {
    if (!(await ensureProviderReady(store.params.model || DEFAULT_FILE_ASR_MODEL))) {
      store.setRuntime({
        alignStage: "error",
        alignStatusText: "缺少 API Key。",
        alignErrorMessage: "请先填写所选识别模型的 API Key。",
      });
      return;
    }

    if (!supportsAlignmentTimestamps(store.params.model)) {
      // 可用模型从目录派生：插件与模型包会增删带时间戳的模型，写死供应商名会误导用户。
      const candidates = timestampCapableLabels("transcription");
      store.setRuntime({
        alignStage: "error",
        alignStatusText: "当前模型不适合文稿对齐。",
        alignErrorMessage: candidates.length
          ? `文稿对齐需要带时间戳的识别结果，请切换到 ${candidates.join("、")}。`
          : "文稿对齐需要带时间戳的识别结果，当前没有已启用的支持模型，请先在设置中启用对应供应商。",
      });
      return;
    }

    const paramsKey = JSON.stringify(normalizeParams(store.params));
    pendingScriptLines = scriptLines;
    pendingAlignFilePath = file.path;
    pendingAlignParamsKey = paramsKey;

    const cache = store.alignRecognition;
    const reusableResult =
      cache && cache.filePath === file.path && cache.paramsKey === paramsKey
        ? cache.result
        : store.result && store.selectedFile?.path === file.path
          ? store.result
          : null;
    if (reusableResult) {
      store.setRuntime({
        alignedLines: null,
        alignEditorCues: null,
        alignErrorMessage: "",
        alignSaveMessage: "",
        alignStatusText: "复用上次识别结果…",
      });
      await runAlign(reusableResult, scriptLines);
      return;
    }

    await listenForJob("align");
    useTranscriptionStore.getState().setRuntime({
      alignStage: "uploading",
      alignJobId: "",
      alignedLines: null,
      alignEditorCues: null,
      alignErrorMessage: "",
      alignSaveMessage: "",
      alignStatusText: "正在准备识别任务…",
    });

    const response = await cmd<{ jobId: string }>(CMD.transcriptionStart, {
      filePath: file.path,
      params: normalizeParams(store.params),
      kind: "align",
    });
    useTranscriptionStore.getState().setRuntime({
      alignJobId: response.jobId,
      alignStatusText: "正在上传音视频文件…",
    });
    adoptStartedJob(response.jobId);
  } catch (error) {
    stopListening();
    useTranscriptionStore.getState().setRuntime({
      alignStage: "error",
      alignStatusText: "识别启动失败。",
      alignErrorMessage: String(error || "识别启动失败"),
    });
  } finally {
    startingJob = false;
  }
}

export async function cancelAlignment() {
  const { alignJobId, alignStage } = useTranscriptionStore.getState();
  if (!alignJobId || (alignStage !== "uploading" && alignStage !== "recognizing")) return;
  useTranscriptionStore.getState().setRuntime({ alignStatusText: "正在取消识别任务…" });
  try {
    await cmd(CMD.transcriptionCancel, { jobId: alignJobId });
  } catch (error) {
    stopListening();
    useTranscriptionStore.getState().setRuntime({
      alignStage: "error",
      alignStatusText: "取消失败。",
      alignErrorMessage: String(error || "取消失败"),
    });
  }
}

export function openProviderSettings() {
  const state = useProviderStore.getState();
  const model = useTranscriptionStore.getState().params.model || DEFAULT_FILE_ASR_MODEL;
  const provider = transcriptionProvider(state.profiles, state.effective("asr"), model);
  useUiStore.getState().openModels(provider ? `provider:${provider.id}` : undefined);
}

export function cleanupTranscriptionListener() {
  stopListening();
}
