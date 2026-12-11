import { useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Captions,
  ClipboardPaste,
  Download,
  FileAudio,
  FileText,
  Minus,
  PencilLine,
  Plus,
  Radio,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { AiOptimizeButton } from "@/components/transcription/AiOptimizeButton";
import { ExportMenuButton } from "@/components/transcription/ExportMenuButton";
import { LocalOptimizeButton } from "@/components/transcription/LocalOptimizeButton";
import { SubtitleEditor } from "@/components/transcription/SubtitleEditor";
import { TimelineWeaveLoader } from "@/components/transcription/TimelineWeaveLoader";
import { Button } from "@/components/ui/Button";
import { ColorInput } from "@/components/ui/ColorInput";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Reveal, Row, ROW_CONTROL_W, SliderRow, SubRows } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { CMD, cmd } from "@/lib/tauri";
import { supportsAlignmentTimestamps } from "@/features/asr/modelOptions";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { hideSubtitlePreview, showSubtitlePreview, toggleSubtitles } from "@/features/subtitles/controller";
import {
  cancelAlignment,
  cancelTranscription,
  currentCustomTerms,
  exportTranscriptionFile,
  openProviderSettings,
  pickScriptFile,
  splitScriptLines,
  startAlignment,
  startTranscription,
  updateSubtitleFormat,
} from "@/features/transcription/controller";
import {
  fileRecognitionIssue,
  formatSize,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import { applyLocalRulesToCues } from "@/features/transcription/localOptimize";
import {
  editableToSrt,
  editableToVtt,
  formatEditableCues,
  parseSubtitleText,
  shiftCuesTiming,
  type EditableCue,
  type ExportFormat,
} from "@/features/transcription/subtitles";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { useTranslationLanguageOptions } from "@/features/translation/languages";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useSubtitleStore, type SubtitleAnchor } from "@/store/useSubtitleStore";
import { notify, notifyError } from "@/store/useToastStore";
import {
  useTranscriptionStore,
  type AlignResultView,
  type SelectedTranscriptionFile,
} from "@/store/useTranscriptionStore";
import { useUiStore, type SimpleSubtitleTabKey } from "@/store/useUiStore";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { SubtitleAsrRow, SubtitleModeRow, SubtitleSourceRow } from "@/views/subtitles/SubtitleSections";
import { useSubtitlePreviewLifecycle } from "@/views/subtitles/SubtitlesPage";
import { TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";
import { SubtitleLivePreview } from "./SubtitleLivePreview";
import { SimpleSplit } from "./SimpleSplit";

const SUBTITLE_HUB_TABS: Array<{ key: SimpleSubtitleTabKey; label: string; icon: React.ReactNode }> = [
  { key: "generate", label: "生成字幕", icon: <Sparkles className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "live", label: "实时字幕", icon: <Radio className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "edit", label: "字幕编辑", icon: <PencilLine className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
];

const SUBTITLE_SWATCHES = [
  { id: "obsidian", label: "纯黑高对比", bg: "#05070a", fg: "#ffffff" },
  { id: "slate", label: "深蓝灰", bg: "#0f172a", fg: "#f8fafc" },
  { id: "light", label: "浅色底", bg: "#ffffff", fg: "#0f172a" },
  { id: "cinema", label: "黑底黄字", bg: "#05070a", fg: "#fde047" },
] as const;

interface ImportedSubtitleFile {
  path: string;
  name: string;
  format: "srt" | "vtt";
}

/**
 * 简单模式「字幕工具」大类：
 * 顶部 3 格按使用频率依次为「生成字幕 / 实时字幕 / 字幕编辑」，与「语音输入」「更多功能」完全同构。
 */
export function SimpleSubtitlesHub({ active = true }: { active?: boolean } = {}) {
  useModelCatalogRevision();
  const subTab = useUiStore((s) => s.simpleSubtitleTab);
  const setSubTab = useUiStore((s) => s.setSimpleSubtitleTab);
  const [tabDir, setTabDir] = useState<SlideDirection>(0);

  const selectSubTab = (next: SimpleSubtitleTabKey) => {
    if (next === subTab) return;
    const prevIdx = SUBTITLE_HUB_TABS.findIndex((item) => item.key === subTab);
    const nextIdx = SUBTITLE_HUB_TABS.findIndex((item) => item.key === next);
    setTabDir(nextIdx > prevIdx ? 1 : -1);
    setSubTab(next);
  };

  // ---------- 1. 生成字幕状态 ----------
  const { hasApiKey } = useTranscriptionSettings();
  const selectedFile = useTranscriptionStore((s) => s.selectedFile);
  const setSelectedFile = useTranscriptionStore((s) => s.setSelectedFile);
  const params = useTranscriptionStore((s) => s.params);
  const subtitleFormat = useTranscriptionStore((s) => s.subtitleFormat);
  const stage = useTranscriptionStore((s) => s.stage);
  const statusText = useTranscriptionStore((s) => s.statusText);
  const errorMessage = useTranscriptionStore((s) => s.errorMessage);
  const jobId = useTranscriptionStore((s) => s.jobId);
  const editorCues = useTranscriptionStore((s) => s.editorCues);
  const scriptText = useTranscriptionStore((s) => s.scriptText);
  const setScriptText = useTranscriptionStore((s) => s.setScriptText);
  const alignStage = useTranscriptionStore((s) => s.alignStage);
  const alignStatusText = useTranscriptionStore((s) => s.alignStatusText);
  const alignErrorMessage = useTranscriptionStore((s) => s.alignErrorMessage);
  const alignJobId = useTranscriptionStore((s) => s.alignJobId);
  const alignEditorCues = useTranscriptionStore((s) => s.alignEditorCues);
  const alignResultView = useTranscriptionStore((s) => s.alignResultView);
  const setRuntime = useTranscriptionStore((s) => s.setRuntime);
  const setAudioPauses = useTranscriptionStore((s) => s.setAudioPauses);

  const [rulesModalOpen, setRulesModalOpen] = useState(false);
  const [scriptModalOpen, setScriptModalOpen] = useState(false);
  const [scriptError, setScriptError] = useState("");
  const { pickState, message: genFileMessage, loadFileInfo, pickFile } = useFilePick(setSelectedFile);
  const genDragActive = useFileDrop(loadFileInfo, active && subTab === "generate");

  const transcribeRunning = stage === "uploading" || stage === "recognizing";
  const alignRunning = alignStage === "uploading" || alignStage === "recognizing" || alignStage === "aligning";
  const genRunning = transcribeRunning || alignRunning;
  const scriptLines = useMemo(() => splitScriptLines(scriptText), [scriptText]);
  const isAlignMode = scriptLines.length > 0;
  const modelSupportsTimestamps = supportsAlignmentTimestamps(params.model);
  const genFileIssue = selectedFile ? fileRecognitionIssue(selectedFile, params.model) : null;
  const activeAlignCues = alignEditorCues ? alignEditorCues[alignResultView] : null;
  const activeGenCues = isAlignMode ? activeAlignCues : editorCues;
  const hasGenSubtitles = Boolean(activeGenCues && activeGenCues.length > 0);
  const activeGenError = (isAlignMode ? alignErrorMessage : errorMessage) || genFileIssue || genFileMessage;
  const activeGenStatus = alignRunning ? (alignStatusText || "正在对齐文稿…") : (statusText || "正在生成字幕…");

  const handleImportScript = async () => {
    setScriptError("");
    try {
      const text = await pickScriptFile();
      if (text !== null) setScriptText(text);
    } catch (error) {
      setScriptError(String(error));
    }
  };

  const handlePasteScript = async () => {
    setScriptError("");
    try {
      const text = await navigator.clipboard.readText();
      if (!text.trim()) {
        setScriptError("剪贴板里没有文本内容");
        return;
      }
      setScriptText(text);
    } catch {
      setScriptError("读取剪贴板失败，请直接在文本框内按 Ctrl+V 粘贴");
    }
  };

  const handleGenExport = async (format: ExportFormat) => {
    const cues = activeGenCues ?? [];
    if (cues.length === 0) return;
    try {
      const path = await exportTranscriptionFile(format, cues, selectedFile, {
        suffix: isAlignMode ? "_aligned" : "",
      });
      if (!path) return;
      notify("已导出");
    } catch (error) {
      notifyError(`导出失败：${String(error)}`);
    }
  };

  const updateGenCues = (next: EditableCue[]) => {
    if (isAlignMode && alignEditorCues) {
      setRuntime({ alignEditorCues: { ...alignEditorCues, [alignResultView]: next } });
    } else {
      setRuntime({ editorCues: next });
    }
  };

  // ---------- 2. 实时字幕状态 ----------
  const liveActive = active && subTab === "live";
  useSubtitlePreviewLifecycle(liveActive);
  const subPrefs = useSubtitleStore((s) => s.prefs);
  const subRunning = useSubtitleStore((s) => s.running);
  const previewActive = useSubtitleStore((s) => s.previewActive);
  const shortcutLabel = useSubtitleStore((s) => s.shortcutLabel);
  const patchSubPrefs = useSubtitleStore((s) => s.patch);
  const { targetOptions } = useTranslationLanguageOptions(subPrefs.translationSourceLang, subPrefs.translationTargetLang);
  const switchToQuick = () => {
    if (previewActive) void hideSubtitlePreview();
  };
  const switchToReal = () => {
    if (!subRunning && !previewActive) void showSubtitlePreview(subPrefs);
  };

  // ---------- 3. 字幕编辑状态 ----------
  const [importedFile, setImportedFile] = useState<ImportedSubtitleFile | null>(null);
  const [importedCues, setImportedCues] = useState<EditableCue[]>([]);
  const [editMedia, setEditMedia] = useState<SelectedTranscriptionFile | null>(null);
  const [editOffsetMs, setEditOffsetMs] = useState(0);
  const [editScopeSeq, setEditScopeSeq] = useState(0);
  const [editSaving, setEditSaving] = useState(false);
  const { pickFile: pickEditMedia } = useFilePick(setEditMedia);
  const localRules = useDictPrefs((s) => s.prefs.localRules);

  const pickSubtitleFile = async () => {
    try {
      const selected = await open({
        multiple: false,
        title: "选择字幕文件",
        filters: [{ name: "字幕文件", extensions: ["srt", "vtt"] }],
      });
      if (!selected || typeof selected !== "string") return;
      const content = await cmd<string>(CMD.readTextFile, { path: selected });
      const parsed = parseSubtitleText(content);
      if (parsed.length === 0) {
        notifyError("未在该文件中解析出有效字幕条目，请确认是标准 SRT 或 VTT 格式");
        return;
      }
      const name = selected.split(/[/\\]/).pop() || "未命名字幕.srt";
      const format = /\.vtt$/i.test(name) ? "vtt" : "srt";
      setImportedFile({ path: selected, name, format });
      setImportedCues(parsed);
      setEditOffsetMs(0);
      setEditScopeSeq((s) => s + 1);
      notify(`已导入 ${parsed.length} 条字幕`);
    } catch (error) {
      notifyError(`导入字幕失败：${String(error)}`);
    }
  };

  const applyEditOffset = (deltaMs: number) => {
    if (importedCues.length === 0) return;
    setImportedCues((prev) => shiftCuesTiming(prev, deltaMs));
    setEditOffsetMs((prev) => prev + deltaMs);
  };

  const applyEditSmartFormat = () => {
    if (importedCues.length === 0) return;
    setImportedCues((prev) =>
      formatEditableCues(prev, {
        stripTrailingPunctuation: subtitleFormat.stripTrailingPunctuation,
        customTerms: currentCustomTerms(),
      }),
    );
    notify("已应用智能排版");
  };

  const applyEditLocalRules = () => {
    if (importedCues.length === 0) return;
    const { cues: next, changedCount } = applyLocalRulesToCues(importedCues, localRules);
    if (changedCount === 0) {
      notify("本地规则：未发现需要清理的内容");
      return;
    }
    setImportedCues(next);
    notify(`本地规则优化完成：调整 ${changedCount} 条`);
  };

  const saveImportedFileInPlace = async () => {
    if (!importedFile || importedCues.length === 0) return;
    setEditSaving(true);
    try {
      const text = importedFile.format === "vtt" ? editableToVtt(importedCues) : editableToSrt(importedCues);
      await cmd(CMD.saveTextFile, { path: importedFile.path, content: text });
      notify(`已保存到 ${importedFile.name}`);
    } catch (error) {
      notifyError(`保存失败：${String(error)}`);
    } finally {
      setEditSaving(false);
    }
  };

  const handleEditExport = async (format: ExportFormat) => {
    if (importedCues.length === 0) return;
    try {
      const path = await exportTranscriptionFile(
        format,
        importedCues,
        importedFile ? { path: importedFile.path, name: importedFile.name, size: 0 } : null,
      );
      if (!path) return;
      notify("已导出");
    } catch (error) {
      notifyError(`导出失败：${String(error)}`);
    }
  };

  const footerNode = subTab === "generate" ? (
    <>
      {activeGenError && (
        <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
          {activeGenError}
        </p>
      )}
      {!hasApiKey && (
        <Button size="sm" onClick={openProviderSettings}>
          去配置语音服务密钥
        </Button>
      )}
      {genRunning ? (
        <Button
          variant="danger"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          onClick={alignRunning ? cancelAlignment : cancelTranscription}
        >
          {alignRunning ? "取消对齐" : "取消生成"}
        </Button>
      ) : isAlignMode ? (
        <Button
          variant="primary"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          disabled={!selectedFile || Boolean(genFileIssue)}
          onClick={() => void startAlignment(selectedFile)}
        >
          开始文稿对齐
        </Button>
      ) : (
        <Button
          variant="primary"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          disabled={!selectedFile || Boolean(genFileIssue)}
          onClick={startTranscription}
        >
          生成字幕
        </Button>
      )}
    </>
  ) : subTab === "live" ? (
    <Button
      variant={subRunning ? "danger" : "primary"}
      onClick={toggleSubtitles}
      className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
    >
      <span>{subRunning ? "停止字幕" : "开始字幕"}</span>
      {shortcutLabel && (
        <span className="ml-1 rounded-[4px] bg-white/18 px-1.5 py-0.5 font-mono text-[11px] font-normal">
          {shortcutLabel}
        </span>
      )}
    </Button>
  ) : (
    <Button
      variant="primary"
      className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
      disabled={!importedFile || importedCues.length === 0 || editSaving}
      onClick={() => void saveImportedFileInPlace()}
    >
      {editSaving ? "正在保存…" : "保存字幕修改"}
    </Button>
  );

  return (
    <>
      <SimpleSplit
        controls={
          <>
            <div
              role="tablist"
              aria-label="字幕工具切换"
              className="grid h-[32px] w-full flex-none grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
            >
              {SUBTITLE_HUB_TABS.map((item) => {
                const isSelected = subTab === item.key;
                return (
                  <button
                    key={item.key}
                    type="button"
                    role="tab"
                    aria-selected={isSelected}
                    onClick={() => selectSubTab(item.key)}
                    className={cn(
                      "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12px] transition-colors duration-[var(--dur-base)]",
                      "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      isSelected
                        ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-semibold text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                        : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                    )}
                  >
                    {item.icon}
                    <span className="truncate">{item.label}</span>
                  </button>
                );
              })}
            </div>

            <CrossSlide
              activeKey={subTab}
              direction={tabDir}
              layout="flow"
              surfaceClassName="bg-[var(--color-bg)]"
            >
              {subTab === "generate" && (
                <div className="flex flex-col gap-[22px]">
                  <div
                    role="button"
                    tabIndex={0}
                    onClick={() => !genRunning && pickState !== "loading" && void pickFile()}
                    onKeyDown={(event) => {
                      if ((event.key === "Enter" || event.key === " ") && !genRunning && pickState !== "loading") {
                        event.preventDefault();
                        void pickFile();
                      }
                    }}
                    className={cn(
                      "cursor-pointer rounded-[var(--radius-md)] border transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      genDragActive
                        ? "border-[var(--color-accent)] bg-[var(--accent-soft)]"
                        : selectedFile
                          ? "border-[var(--color-line-strong)] bg-[var(--color-surface)] hover:border-[var(--color-line-hover)]"
                          : "border-dashed border-[var(--color-line-strong)] bg-[var(--color-surface)]/70 hover:border-[var(--color-accent)] hover:bg-[var(--accent-soft)]",
                      selectedFile ? "flex items-center justify-between gap-2.5 px-3.5 py-3" : "flex flex-col items-center gap-1.5 px-4 py-5 text-center",
                    )}
                  >
                    {selectedFile ? (
                      <>
                        <div className="flex min-w-0 items-center gap-2.5">
                          <FileAudio className="h-4 w-4 flex-none text-[var(--color-accent-text)]" strokeWidth={1.75} aria-hidden />
                          <div className="min-w-0">
                            <div className="truncate text-[13px] font-medium text-[var(--color-fg)]">{selectedFile.name}</div>
                            <div className="mt-0.5 text-[11.5px] tabular-nums text-[var(--color-fg-subtle)]">{formatSize(selectedFile.size)}</div>
                          </div>
                        </div>
                        <Button
                          size="sm"
                          disabled={genRunning || pickState === "loading"}
                          onClick={(event) => {
                            event.stopPropagation();
                            void pickFile();
                          }}
                        >
                          更换
                        </Button>
                      </>
                    ) : (
                      <>
                        <Download className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                        <div className="text-[13px] font-medium text-[var(--color-fg)]">选择或拖入音视频文件</div>
                        <div className="text-[11.5px] text-[var(--color-fg-subtle)]">MP4 · MOV · MP3 · WAV · M4A</div>
                      </>
                    )}
                  </div>

                  <Group title="生成设置">
                    <TranscriptionModelRow forSubtitles />
                    <Row label="文稿对齐" hint="导入或粘贴原始文稿，按音频自动匹配每句起止时间并生成精准字幕。">
                      <Button
                        size="sm"
                        variant={isAlignMode ? "ghost" : "text"}
                        disabled={genRunning || (!modelSupportsTimestamps && !isAlignMode)}
                        title={!modelSupportsTimestamps && !isAlignMode ? "当前模型不支持时间戳" : undefined}
                        onClick={() => {
                          setScriptError("");
                          setScriptModalOpen(true);
                        }}
                      >
                        <PencilLine className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                        <span>{isAlignMode ? `已载入 ${scriptLines.length} 行` : "编辑"}</span>
                      </Button>
                      {isAlignMode && (
                        <button
                          type="button"
                          title="清空文稿"
                          aria-label="清空文稿"
                          disabled={genRunning}
                          onClick={() => setScriptText("")}
                          className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                        >
                          <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                        </button>
                      )}
                    </Row>
                    <Row label="智能排版" hint="保持英文词组完整不拆分，自动补全中英文空格、规范常见词大小写，并清理字幕行尾弱标点。">
                      <Switch
                        checked={subtitleFormat.smartFormat}
                        onChange={(smartFormat) => updateSubtitleFormat({ smartFormat })}
                        label="智能排版"
                      />
                    </Row>
                    {!isAlignMode && (
                      <Row label="本地规则" hint="与语音输入共用同一套本地规则，生成完成后自动清理语气词、口吃与自定义替换词，零费用且保留时间戳。">
                        <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                          管理
                        </Button>
                        <Switch
                          checked={subtitleFormat.localRulesEnabled}
                          onChange={(localRulesEnabled) => updateSubtitleFormat({ localRulesEnabled })}
                          label="本地规则"
                        />
                      </Row>
                    )}
                  </Group>
                </div>
              )}

              {subTab === "live" && (
                <div className="flex flex-col gap-[22px]">
                  <Group title="识别">
                    <SubtitleSourceRow />
                    <SubtitleAsrRow />
                    <Row label="双语翻译" hint="每句话识别完成后自动翻译并同步显示译文。">
                      <Switch
                        checked={subPrefs.translationEnabled}
                        onChange={(translationEnabled) => patchSubPrefs({ translationEnabled })}
                        label="双语翻译"
                      />
                    </Row>
                    <Reveal open={subPrefs.translationEnabled}>
                      <SubRows>
                        <TranslationModelRow />
                        <Row label="目标语言">
                          <Select
                            className={ROW_CONTROL_W}
                            aria-label="目标语言"
                            value={subPrefs.translationTargetLang}
                            onChange={(event) => patchSubPrefs({ translationTargetLang: event.target.value })}
                          >
                            {targetOptions.map((option) => (
                              <option key={option.value} value={option.value} disabled={option.disabled}>
                                {option.label}
                              </option>
                            ))}
                          </Select>
                        </Row>
                      </SubRows>
                    </Reveal>
                  </Group>

                  <Group title="样式">
                    <SubtitleModeRow />
                    <Reveal open={subPrefs.mode === "scroll"}>
                      <SubRows>
                        <SliderRow
                          label="显示行数"
                          min={1}
                          max={4}
                          step={1}
                          defaultValue={2}
                          value={subPrefs.lineCount}
                          format={(v) => `${v} 行`}
                          onChange={(lineCount) => patchSubPrefs({ lineCount })}
                        />
                      </SubRows>
                    </Reveal>
                    <Row label="位置">
                      <Tabs<SubtitleAnchor>
                        variant="view"
                        ariaLabel="位置"
                        tabs={[
                          { key: "bottom", label: "底部" },
                          { key: "top", label: "顶部" },
                        ]}
                        active={subPrefs.anchor === "top" ? "top" : "bottom"}
                        onChange={(anchor) => patchSubPrefs({ anchor })}
                      />
                    </Row>
                    <SliderRow
                      label="位置偏移"
                      min={-17}
                      max={20}
                      step={0.5}
                      defaultValue={6}
                      value={subPrefs.offsetYPercent}
                      format={(v) => `${v.toFixed(1)}%`}
                      onChange={(offsetYPercent) => patchSubPrefs({ offsetYPercent })}
                    />
                    <SliderRow
                      label="字号"
                      min={1.5}
                      max={6}
                      step={0.1}
                      defaultValue={2.6}
                      value={subPrefs.fontSizePercent}
                      format={(v) => `${v.toFixed(1)}%`}
                      onChange={(fontSizePercent) => patchSubPrefs({ fontSizePercent })}
                    />
                    <SliderRow
                      label="字幕宽度"
                      min={20}
                      max={70}
                      step={1}
                      defaultValue={46}
                      value={subPrefs.widthPercent}
                      format={(v) => `${v}%`}
                      onChange={(widthPercent) => patchSubPrefs({ widthPercent })}
                    />
                    <SliderRow
                      label="背景不透明"
                      min={0}
                      max={100}
                      step={1}
                      defaultValue={72}
                      value={subPrefs.backgroundOpacity}
                      format={(v) => `${v}%`}
                      onChange={(backgroundOpacity) => patchSubPrefs({ backgroundOpacity })}
                    />
                    <SliderRow
                      label="圆角"
                      min={0}
                      max={36}
                      step={1}
                      defaultValue={18}
                      value={subPrefs.rounded}
                      format={(v) => `${v}px`}
                      onChange={(rounded) => patchSubPrefs({ rounded })}
                    />
                    <Row label="配色预设">
                      <div className="flex items-center gap-1.5">
                        {SUBTITLE_SWATCHES.map((swatch) => {
                          const selected =
                            subPrefs.backgroundColor.toLowerCase() === swatch.bg.toLowerCase() &&
                            subPrefs.textColor.toLowerCase() === swatch.fg.toLowerCase();
                          return (
                            <button
                              key={swatch.id}
                              type="button"
                              title={swatch.label}
                              aria-label={swatch.label}
                              aria-pressed={selected}
                              onClick={() => patchSubPrefs({ backgroundColor: swatch.bg, textColor: swatch.fg })}
                              className={cn(
                                "grid h-6 w-7 cursor-pointer place-items-center rounded-[5px] border text-[11px] font-bold transition-transform hover:-translate-y-px focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                                selected ? "border-[var(--color-accent)] ring-2 ring-[var(--accent-soft)]" : "border-[var(--color-line-strong)]",
                              )}
                              style={{ backgroundColor: swatch.bg, color: swatch.fg }}
                            >
                              A
                            </button>
                          );
                        })}
                      </div>
                    </Row>
                    <Row label="自定义颜色">
                      <div className="flex items-center gap-3">
                        <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                          <span>字体</span>
                          <ColorInput
                            value={subPrefs.textColor}
                            onChange={(textColor) => patchSubPrefs({ textColor })}
                            label="字体颜色"
                            className="h-6 w-6 p-0.5"
                          />
                        </label>
                        <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                          <span>背景</span>
                          <ColorInput
                            value={subPrefs.backgroundColor}
                            onChange={(backgroundColor) => patchSubPrefs({ backgroundColor })}
                            label="背景颜色"
                            className="h-6 w-6 p-0.5"
                          />
                        </label>
                      </div>
                    </Row>
                    <Row label="位移动画" hint="字幕新增文字、切换或滚动时的平滑滑动过渡。">
                      <Switch
                        checked={subPrefs.motionEnabled}
                        onChange={(motionEnabled) => patchSubPrefs({ motionEnabled })}
                        label="位移动画"
                      />
                    </Row>
                    <Row label="淡入动画" hint="新识别出的文字渐显出现。">
                      <Switch
                        checked={subPrefs.fadeEnabled}
                        onChange={(fadeEnabled) => patchSubPrefs({ fadeEnabled })}
                        label="淡入动画"
                      />
                    </Row>
                    <Row label="鼠标穿透" hint="开启后点击字幕正文直接穿透到下方窗口；移入字幕时右上角按钮仍可点击。">
                      <Switch
                        checked={subPrefs.clickThrough}
                        onChange={(clickThrough) => patchSubPrefs({ clickThrough })}
                        label="鼠标穿透"
                      />
                    </Row>
                  </Group>
                </div>
              )}

              {subTab === "edit" && (
                <div className="flex flex-col gap-[22px]">
                  <div
                    role="button"
                    tabIndex={0}
                    onClick={() => void pickSubtitleFile()}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        void pickSubtitleFile();
                      }
                    }}
                    className={cn(
                      "cursor-pointer rounded-[var(--radius-md)] border transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      importedFile
                        ? "flex items-center justify-between gap-2.5 border-[var(--color-line-strong)] bg-[var(--color-surface)] px-3.5 py-3 hover:border-[var(--color-line-hover)]"
                        : "flex flex-col items-center gap-1.5 border-dashed border-[var(--color-line-strong)] bg-[var(--color-surface)]/70 px-4 py-5 text-center hover:border-[var(--color-accent)] hover:bg-[var(--accent-soft)]",
                    )}
                  >
                    {importedFile ? (
                      <>
                        <div className="flex min-w-0 items-center gap-2.5">
                          <FileText className="h-4 w-4 flex-none text-[var(--color-accent-text)]" strokeWidth={1.75} aria-hidden />
                          <div className="min-w-0">
                            <div className="truncate text-[13px] font-medium text-[var(--color-fg)]">{importedFile.name}</div>
                            <div className="mt-0.5 text-[11.5px] tabular-nums text-[var(--color-fg-subtle)]">
                              {importedFile.format.toUpperCase()} · {importedCues.length} 条字幕
                            </div>
                          </div>
                        </div>
                        <Button
                          size="sm"
                          onClick={(event) => {
                            event.stopPropagation();
                            void pickSubtitleFile();
                          }}
                        >
                          导入
                        </Button>
                      </>
                    ) : (
                      <>
                        <Download className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                        <div className="text-[13px] font-medium text-[var(--color-fg)]">导入已有字幕文件</div>
                        <div className="text-[11.5px] text-[var(--color-fg-subtle)]">支持 SRT · WebVTT 直接打开精修</div>
                      </>
                    )}
                  </div>

                  <Group title="配对与批量调整">
                    <Row label="关联音视频" hint="可选：关联对应音频或视频后，底部波形播放器自动启用，边听边校对更准确。">
                      {editMedia ? (
                        <div className="flex items-center gap-1.5">
                          <span className="max-w-[116px] truncate text-xs text-[var(--color-fg-muted)]" title={editMedia.name}>
                            {editMedia.name}
                          </span>
                          <Button size="sm" variant="text" onClick={() => setEditMedia(null)}>
                            移除
                          </Button>
                        </div>
                      ) : (
                        <Button size="sm" variant="text" onClick={() => void pickEditMedia()}>
                          选择文件
                        </Button>
                      )}
                    </Row>
                    <Row label="整体时间偏移" hint="一次性将全部字幕整体提前或延后，适合修整片头剪辑带来的统一时差。">
                      <div className="flex items-center gap-1">
                        <Button
                          size="sm"
                          variant="text"
                          disabled={importedCues.length === 0}
                          aria-label="提前 100 毫秒"
                          onClick={() => applyEditOffset(-100)}
                          className="w-7 px-0"
                        >
                          <Minus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                        </Button>
                        <span className="w-16 text-center font-mono text-xs tabular-nums text-[var(--color-fg-muted)]">
                          {editOffsetMs >= 0 ? `+${editOffsetMs}` : editOffsetMs}ms
                        </span>
                        <Button
                          size="sm"
                          variant="text"
                          disabled={importedCues.length === 0}
                          aria-label="延后 100 毫秒"
                          onClick={() => applyEditOffset(100)}
                          className="w-7 px-0"
                        >
                          <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                        </Button>
                      </div>
                    </Row>
                    <Row label="智能排版" hint="一键规范中英空格、常见词大小写与行尾多余标点。">
                      <Button size="sm" variant="text" disabled={importedCues.length === 0} onClick={applyEditSmartFormat}>
                        应用
                      </Button>
                    </Row>
                    <Row label="本地规则清理" hint="按本地规则一键清理语气词、口吃与自定义替换词。">
                      <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                        管理
                      </Button>
                      <Button size="sm" variant="text" disabled={importedCues.length === 0} onClick={applyEditLocalRules}>
                        清理
                      </Button>
                    </Row>
                  </Group>
                </div>
              )}
            </CrossSlide>
          </>
        }
        footer={footerNode}
        stageClassName={cn(
          "p-0 items-stretch justify-stretch",
          subTab === "live" ? "bg-[var(--color-bg-stage)]" : "bg-[var(--color-bg)]",
        )}
        stage={
          <CrossSlide
            activeKey={subTab}
            direction={tabDir}
            layout="fill"
            className="h-full w-full"
            surfaceClassName={subTab === "live" ? "bg-[var(--color-bg-stage)]" : "bg-[var(--color-bg)]"}
          >
            {subTab === "generate" && (
              <div className="flex h-full min-h-0 w-full flex-col">
                {genRunning ? (
                  <div className="flex h-full w-full items-center justify-center px-8">
                    <TimelineWeaveLoader label={activeGenStatus} />
                  </div>
                ) : hasGenSubtitles ? (
                  <SubtitleEditor
                    active={active && subTab === "generate"}
                    variant="compact"
                    frameless
                    mediaPath={selectedFile?.path ?? null}
                    cues={activeGenCues ?? []}
                    onCuesChange={updateGenCues}
                    undoScopeKey={`${selectedFile?.path ?? ""}:${isAlignMode ? `align:${alignJobId}:${alignResultView}` : `transcribe:${jobId}`}`}
                    onPausesDetected={setAudioPauses}
                    headerLeft={
                      isAlignMode && alignEditorCues ? (
                        <Tabs<AlignResultView>
                          variant="view"
                          ariaLabel="对齐结果视图"
                          tabs={[
                            { key: "script", label: "完全按文稿" },
                            { key: "optimized", label: "识别修正" },
                          ]}
                          active={alignResultView}
                          onChange={(value) => setRuntime({ alignResultView: value })}
                        />
                      ) : undefined
                    }
                    headerRight={
                      <>
                        {!isAlignMode && <LocalOptimizeButton />}
                        {!isAlignMode && <AiOptimizeButton />}
                        <ExportMenuButton onSelect={(format) => void handleGenExport(format)} />
                      </>
                    }
                  />
                ) : (
                  <div className="flex h-full w-full flex-col items-center justify-center gap-2.5 text-center px-8">
                    <Captions className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                    <p className="text-[13px] text-[var(--color-fg-subtle)]">选择音视频后即可生成带时间轴的 SRT / VTT 字幕</p>
                  </div>
                )}
              </div>
            )}

            {subTab === "live" && (
              <div className="flex h-full w-full items-center justify-center px-8 py-7">
                <SubtitleLivePreview
                  active={liveActive}
                  prefs={subPrefs}
                  running={subRunning}
                  previewActive={previewActive}
                  onSwitchQuick={switchToQuick}
                  onSwitchReal={switchToReal}
                />
              </div>
            )}

            {subTab === "edit" && (
              <div className="flex h-full min-h-0 w-full flex-col">
                {importedCues.length > 0 ? (
                  <SubtitleEditor
                    active={active && subTab === "edit"}
                    variant="compact"
                    frameless
                    mediaPath={editMedia?.path ?? null}
                    cues={importedCues}
                    onCuesChange={setImportedCues}
                    undoScopeKey={`edit:${importedFile?.path ?? ""}:${editScopeSeq}`}
                    headerLeft={
                      <span className="truncate text-xs font-medium text-[var(--color-fg-muted)]">
                        {importedFile?.name ?? "字幕精修"}
                      </span>
                    }
                    headerRight={
                      <ExportMenuButton onSelect={(format) => void handleEditExport(format)} />
                    }
                    emptyMediaNotice={
                      <>
                        <span>纯字幕编辑模式 · 关联对应音视频后将自动启用底部波形播放器</span>
                        <Button size="sm" variant="text" onClick={() => void pickEditMedia()}>
                          关联音视频
                        </Button>
                      </>
                    }
                  />
                ) : (
                  <div className="flex h-full w-full flex-col items-center justify-center gap-3 text-center px-8">
                    <FileText className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                    <div className="space-y-1">
                      <p className="text-[13px] font-medium text-[var(--color-fg-muted)]">导入已有 SRT / VTT 字幕直接精修</p>
                      <p className="text-xs text-[var(--color-fg-subtle)]">支持改字、微调时间轴、拆分合并、整体偏移，可选挂载音视频边听边校</p>
                    </div>
                    <Button size="sm" variant="primary" onClick={() => void pickSubtitleFile()}>
                      <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                      <span>导入字幕文件</span>
                    </Button>
                  </div>
                )}
              </div>
            )}
          </CrossSlide>
        }
      />

      <Modal
        open={scriptModalOpen}
        onClose={() => setScriptModalOpen(false)}
        title="文稿对齐"
        padded={false}
        className="h-[68vh] max-h-[580px] max-w-[600px]"
        bodyClassName="flex flex-col overflow-hidden"
        footer={
          <>
            {scriptError && (
              <span role="alert" className="mr-auto min-w-0 truncate text-xs text-[var(--color-err)]">
                {scriptError}
              </span>
            )}
            <Button size="sm" variant="primary" onClick={() => setScriptModalOpen(false)}>
              完成
            </Button>
          </>
        }
      >
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] px-5 py-2.5">
          <div className="flex items-center gap-1.5">
            <Button size="sm" onClick={() => void handleImportScript()}>
              <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>导入</span>
            </Button>
            <Button size="sm" onClick={() => void handlePasteScript()}>
              <ClipboardPaste className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>粘贴</span>
            </Button>
          </div>
          <Button
            size="sm"
            variant="dangerText"
            disabled={!scriptText}
            onClick={() => {
              setScriptText("");
              setScriptError("");
            }}
          >
            <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            <span>清空</span>
          </Button>
        </div>
        <textarea
          value={scriptText}
          onChange={(event) => setScriptText(event.target.value)}
          placeholder="每行一句粘贴或导入完整口播文稿，对齐时将按音频自动匹配每句起止时间…"
          className="select-text min-h-0 flex-1 resize-none border-0 bg-transparent px-5 py-4 text-[13.5px] leading-relaxed text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] focus:outline-none"
        />
      </Modal>

      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
    </>
  );
}
