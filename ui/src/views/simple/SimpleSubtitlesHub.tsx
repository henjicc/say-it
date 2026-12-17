import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { useT } from "@/i18n";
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
import {
  exportLiveSubtitles,
  hideSubtitlePreview,
  LIVE_SUBTITLE_EXPORT_FORMATS,
  showSubtitlePreview,
  toggleSubtitles,
} from "@/features/subtitles/controller";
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
import { useSubtitleFilterStore } from "@/store/useSubtitleFilterStore";
import { useSubtitleStore, type SubtitleAnchor } from "@/store/useSubtitleStore";
import { notify, notifyError } from "@/store/useToastStore";
import {
  useTranscriptionStore,
  type AlignResultView,
  type SelectedTranscriptionFile,
} from "@/store/useTranscriptionStore";
import { useUiStore, type SimpleSubtitleTabKey } from "@/store/useUiStore";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { SubtitleFilterModal } from "@/views/SubtitleFilterPanel";
import { SubtitleAsrRow, SubtitleModeRow, SubtitleSourceRow } from "@/views/subtitles/SubtitleSections";
import { useSubtitlePreviewLifecycle } from "@/views/subtitles/SubtitlesPage";
import { TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";
import { SubtitleLivePreview } from "./SubtitleLivePreview";
import { SimpleSplit } from "./SimpleSplit";

const SUBTITLE_HUB_TAB_KEYS: readonly SimpleSubtitleTabKey[] = ["generate", "live", "edit"];

const SUBTITLE_SWATCH_DEFS = [
  { id: "obsidian", labelKey: "subtitles.hub.swatch.obsidian", bg: "#05070a", fg: "#ffffff" },
  { id: "slate", labelKey: "subtitles.hub.swatch.slate", bg: "#0f172a", fg: "#f8fafc" },
  { id: "light", labelKey: "subtitles.hub.swatch.light", bg: "#ffffff", fg: "#0f172a" },
  { id: "cinema", labelKey: "subtitles.hub.swatch.cinema", bg: "#05070a", fg: "#fde047" },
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
  const t = useT();
  useModelCatalogRevision();
  const subTab = useUiStore((s) => s.simpleSubtitleTab);
  const setSubTab = useUiStore((s) => s.setSimpleSubtitleTab);
  const [tabDir, setTabDir] = useState<SlideDirection>(0);

  const subtitleHubTabs: Array<{ key: SimpleSubtitleTabKey; label: string; icon: React.ReactNode }> = [
    { key: "generate", label: t("subtitles.hub.tab.generate"), icon: <Sparkles className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
    { key: "live", label: t("subtitles.hub.tab.live"), icon: <Radio className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
    { key: "edit", label: t("subtitles.hub.tab.edit"), icon: <PencilLine className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  ];

  const selectSubTab = (next: SimpleSubtitleTabKey) => {
    if (next === subTab) return;
    const prevIdx = SUBTITLE_HUB_TAB_KEYS.indexOf(subTab);
    const nextIdx = SUBTITLE_HUB_TAB_KEYS.indexOf(next);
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
  const [filterModalOpen, setFilterModalOpen] = useState(false);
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
  const activeGenStatus = alignRunning
    ? (alignStatusText || t("subtitles.hub.generate.aligningFallback"))
    : (statusText || t("subtitles.hub.generate.generatingFallback"));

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
        setScriptError(t("subtitles.hub.script.clipboardEmpty"));
        return;
      }
      setScriptText(text);
    } catch {
      setScriptError(t("subtitles.hub.script.clipboardFailed"));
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
      notify(t("subtitles.hub.exported"));
    } catch (error) {
      notifyError(t("subtitles.hub.exportFailed", { error: String(error) }));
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
  const recordCount = useSubtitleStore((s) => s.recordCount);
  const shortcutLabel = useSubtitleStore((s) => s.shortcutLabel);

  const handleLiveExport = async (format: ExportFormat) => {
    try {
      const path = await exportLiveSubtitles(format);
      if (path) notify(t("subtitles.hub.exported"));
    } catch (error) {
      notifyError(t("subtitles.hub.exportFailed", { error: String(error) }));
    }
  };
  const patchSubPrefs = useSubtitleStore((s) => s.patch);
  const filterConfig = useSubtitleFilterStore((s) => s.config);
  const loadFilter = useSubtitleFilterStore((s) => s.load);
  const patchFilter = useSubtitleFilterStore((s) => s.patch);
  useEffect(() => {
    void loadFilter().catch(() => {});
  }, [loadFilter]);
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
        title: t("subtitles.hub.edit.pickTitle"),
        filters: [{ name: t("subtitles.hub.edit.filterName"), extensions: ["srt", "vtt"] }],
      });
      if (!selected || typeof selected !== "string") return;
      const content = await cmd<string>(CMD.readTextFile, { path: selected });
      const parsed = parseSubtitleText(content);
      if (parsed.length === 0) {
        notifyError(t("subtitles.hub.edit.parseEmpty"));
        return;
      }
      const name = selected.split(/[/\\]/).pop() || t("subtitles.hub.edit.untitledFile");
      const format = /\.vtt$/i.test(name) ? "vtt" : "srt";
      setImportedFile({ path: selected, name, format });
      setImportedCues(parsed);
      setEditOffsetMs(0);
      setEditScopeSeq((s) => s + 1);
      notify(t("subtitles.hub.edit.importedCount", { count: parsed.length }));
    } catch (error) {
      notifyError(t("subtitles.hub.edit.importFailed", { error: String(error) }));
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
    notify(t("subtitles.hub.edit.smartFormatApplied"));
  };

  const applyEditLocalRules = () => {
    if (importedCues.length === 0) return;
    const { cues: next, changedCount } = applyLocalRulesToCues(importedCues, localRules);
    if (changedCount === 0) {
      notify(t("subtitles.hub.edit.localRulesNoChanges"));
      return;
    }
    setImportedCues(next);
    notify(t("subtitles.hub.edit.localRulesApplied", { count: changedCount }));
  };

  const saveImportedFileInPlace = async () => {
    if (!importedFile || importedCues.length === 0) return;
    setEditSaving(true);
    try {
      const text = importedFile.format === "vtt" ? editableToVtt(importedCues) : editableToSrt(importedCues);
      await cmd(CMD.saveTextFile, { path: importedFile.path, content: text });
      notify(t("subtitles.hub.edit.savedTo", { name: importedFile.name }));
    } catch (error) {
      notifyError(t("subtitles.hub.edit.saveFailed", { error: String(error) }));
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
      notify(t("subtitles.hub.exported"));
    } catch (error) {
      notifyError(t("subtitles.hub.exportFailed", { error: String(error) }));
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
          {t("subtitles.hub.generate.configureKey")}
        </Button>
      )}
      {genRunning ? (
        <Button
          variant="danger"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          onClick={alignRunning ? cancelAlignment : cancelTranscription}
        >
          {alignRunning ? t("subtitles.hub.generate.cancelAlign") : t("subtitles.hub.generate.cancelGenerate")}
        </Button>
      ) : isAlignMode ? (
        <Button
          variant="primary"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          disabled={!selectedFile || Boolean(genFileIssue)}
          onClick={() => void startAlignment(selectedFile)}
        >
          {t("subtitles.hub.generate.startAlign")}
        </Button>
      ) : (
        <Button
          variant="primary"
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
          disabled={!selectedFile || Boolean(genFileIssue)}
          onClick={startTranscription}
        >
          {t("subtitles.page.groupGenerate")}
        </Button>
      )}
    </>
  ) : subTab === "live" ? (
    <Button
      variant={subRunning ? "danger" : "primary"}
      onClick={toggleSubtitles}
      className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
    >
      <span>{subRunning ? t("subtitles.page.stopCaptions") : t("subtitles.page.startCaptions")}</span>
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
      {editSaving ? t("subtitles.hub.edit.saving") : t("subtitles.hub.edit.saveChanges")}
    </Button>
  );

  return (
    <>
      <SimpleSplit
        controls={
          <>
            <div
              role="tablist"
              aria-label={t("subtitles.hub.tabsAria")}
              className="grid h-[32px] w-full flex-none grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
            >
              {subtitleHubTabs.map((item) => {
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
                          {t("subtitles.hub.generate.replaceFile")}
                        </Button>
                      </>
                    ) : (
                      <>
                        <Download className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                        <div className="text-[13px] font-medium text-[var(--color-fg)]">{t("subtitles.hub.generate.pickOrDropMedia")}</div>
                        <div className="text-[11.5px] text-[var(--color-fg-subtle)]">MP4 · MOV · MP3 · WAV · M4A</div>
                      </>
                    )}
                  </div>

                  <Group title={t("subtitles.hub.generate.settingsGroup")}>
                    <TranscriptionModelRow forSubtitles />
                    <Row label={t("subtitles.hub.generate.scriptAlign")} hint={t("subtitles.hub.generate.scriptAlignHint")}>
                      <Button
                        size="sm"
                        variant={isAlignMode ? "ghost" : "text"}
                        disabled={genRunning || (!modelSupportsTimestamps && !isAlignMode)}
                        title={!modelSupportsTimestamps && !isAlignMode ? t("subtitles.hub.generate.noTimestamps") : undefined}
                        onClick={() => {
                          setScriptError("");
                          setScriptModalOpen(true);
                        }}
                      >
                        <PencilLine className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                        <span>{isAlignMode ? t("subtitles.hub.generate.scriptLoaded", { count: scriptLines.length }) : t("subtitles.hub.generate.editScript")}</span>
                      </Button>
                      {isAlignMode && (
                        <button
                          type="button"
                          title={t("subtitles.hub.generate.clearScript")}
                          aria-label={t("subtitles.hub.generate.clearScript")}
                          disabled={genRunning}
                          onClick={() => setScriptText("")}
                          className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                        >
                          <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                        </button>
                      )}
                    </Row>
                    <Row label={t("subtitles.hub.generate.smartFormat")} hint={t("subtitles.hub.generate.smartFormatHint")}>
                      <Switch
                        checked={subtitleFormat.smartFormat}
                        onChange={(smartFormat) => updateSubtitleFormat({ smartFormat })}
                        label={t("subtitles.hub.generate.smartFormat")}
                      />
                    </Row>
                    {!isAlignMode && (
                      <Row label={t("subtitles.hub.generate.localRules")} hint={t("subtitles.hub.generate.localRulesHint")}>
                        <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                          {t("subtitles.hub.manage")}
                        </Button>
                        <Switch
                          checked={subtitleFormat.localRulesEnabled}
                          onChange={(localRulesEnabled) => updateSubtitleFormat({ localRulesEnabled })}
                          label={t("subtitles.hub.generate.localRules")}
                        />
                      </Row>
                    )}
                  </Group>
                </div>
              )}

              {subTab === "live" && (
                <div className="flex flex-col gap-[22px]">
                  <Group title={t("subtitles.page.groupRecognition")}>
                    <SubtitleSourceRow />
                    <SubtitleAsrRow />
                    <Row label={t("subtitles.hub.live.bilingualTranslation")} hint={t("subtitles.hub.live.bilingualTranslationHint")}>
                      <Switch
                        checked={subPrefs.translationEnabled}
                        onChange={(translationEnabled) => patchSubPrefs({ translationEnabled })}
                        label={t("subtitles.hub.live.bilingualTranslation")}
                      />
                    </Row>
                    <Reveal open={subPrefs.translationEnabled}>
                      <SubRows>
                        <TranslationModelRow />
                        <Row label={t("subtitles.translation.targetLang")}>
                          <Select
                            className={ROW_CONTROL_W}
                            aria-label={t("subtitles.translation.targetLang")}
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
                    <Row label={t("subtitles.filter.simpleRowLabel")} hint={t("subtitles.filter.enableHint")}>
                      <Button size="sm" variant="text" onClick={() => setFilterModalOpen(true)}>
                        {filterConfig.rules.length > 0
                          ? t("subtitles.filter.manageWithCount", { count: filterConfig.rules.length })
                          : t("subtitles.hub.manage")}
                      </Button>
                      <Switch
                        checked={filterConfig.enabled}
                        onChange={(enabled) => {
                          void patchFilter({ enabled }).catch((error) => {
                            notifyError(t("subtitles.filter.saveFailed", { error: String(error) }));
                          });
                        }}
                        label={t("subtitles.filter.simpleRowLabel")}
                      />
                    </Row>
                  </Group>

                  <Group title={t("subtitles.page.node.style")}>
                    <SubtitleModeRow />
                    <Reveal open={subPrefs.mode === "scroll"}>
                      <SubRows>
                        <SliderRow
                          label={t("subtitles.style.lineCount")}
                          min={1}
                          max={4}
                          step={1}
                          defaultValue={2}
                          value={subPrefs.lineCount}
                          format={(v) => (v === 1 ? t("subtitles.style.linesCountOne", { count: v }) : t("subtitles.style.linesCount", { count: v }))}
                          onChange={(lineCount) => patchSubPrefs({ lineCount })}
                        />
                      </SubRows>
                    </Reveal>
                    <Row label={t("subtitles.style.position")}>
                      <Tabs<SubtitleAnchor>
                        variant="view"
                        ariaLabel={t("subtitles.style.position")}
                        tabs={[
                          { key: "bottom", label: t("subtitles.hub.live.anchorBottom") },
                          { key: "top", label: t("subtitles.hub.live.anchorTop") },
                        ]}
                        active={subPrefs.anchor === "top" ? "top" : "bottom"}
                        onChange={(anchor) => patchSubPrefs({ anchor })}
                      />
                    </Row>
                    <SliderRow
                      label={t("subtitles.style.offsetY")}
                      min={-17}
                      max={20}
                      step={0.5}
                      defaultValue={6}
                      value={subPrefs.offsetYPercent}
                      format={(v) => `${v.toFixed(1)}%`}
                      onChange={(offsetYPercent) => patchSubPrefs({ offsetYPercent })}
                    />
                    <SliderRow
                      label={t("subtitles.style.fontSize")}
                      min={1.5}
                      max={6}
                      step={0.1}
                      defaultValue={2.6}
                      value={subPrefs.fontSizePercent}
                      format={(v) => `${v.toFixed(1)}%`}
                      onChange={(fontSizePercent) => patchSubPrefs({ fontSizePercent })}
                    />
                    <SliderRow
                      label={t("subtitles.style.width")}
                      min={20}
                      max={70}
                      step={1}
                      defaultValue={46}
                      value={subPrefs.widthPercent}
                      format={(v) => `${v}%`}
                      onChange={(widthPercent) => patchSubPrefs({ widthPercent })}
                    />
                    <SliderRow
                      label={t("subtitles.style.backgroundOpacity")}
                      min={0}
                      max={100}
                      step={1}
                      defaultValue={72}
                      value={subPrefs.backgroundOpacity}
                      format={(v) => `${v}%`}
                      onChange={(backgroundOpacity) => patchSubPrefs({ backgroundOpacity })}
                    />
                    <SliderRow
                      label={t("subtitles.style.rounded")}
                      min={0}
                      max={36}
                      step={1}
                      defaultValue={18}
                      value={subPrefs.rounded}
                      format={(v) => `${v}px`}
                      onChange={(rounded) => patchSubPrefs({ rounded })}
                    />
                    <Row label={t("subtitles.hub.live.colorPresets")}>
                      <div className="flex items-center gap-1.5">
                        {SUBTITLE_SWATCH_DEFS.map((swatch) => {
                          const swatchLabel = t(swatch.labelKey);
                          const selected =
                            subPrefs.backgroundColor.toLowerCase() === swatch.bg.toLowerCase() &&
                            subPrefs.textColor.toLowerCase() === swatch.fg.toLowerCase();
                          return (
                            <button
                              key={swatch.id}
                              type="button"
                              title={swatchLabel}
                              aria-label={swatchLabel}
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
                    <Row label={t("subtitles.hub.live.customColors")}>
                      <div className="flex items-center gap-3">
                        <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                          <span>{t("subtitles.hub.live.colorTextShort")}</span>
                          <ColorInput
                            value={subPrefs.textColor}
                            onChange={(textColor) => patchSubPrefs({ textColor })}
                            label={t("subtitles.style.textColor")}
                            className="h-6 w-6 p-0.5"
                          />
                        </label>
                        <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                          <span>{t("subtitles.hub.live.colorBgShort")}</span>
                          <ColorInput
                            value={subPrefs.backgroundColor}
                            onChange={(backgroundColor) => patchSubPrefs({ backgroundColor })}
                            label={t("subtitles.style.backgroundColor")}
                            className="h-6 w-6 p-0.5"
                          />
                        </label>
                      </div>
                    </Row>
                    <Row label={t("subtitles.style.motionEnabled")} hint={t("subtitles.hub.live.motionHint")}>
                      <Switch
                        checked={subPrefs.motionEnabled}
                        onChange={(motionEnabled) => patchSubPrefs({ motionEnabled })}
                        label={t("subtitles.style.motionEnabled")}
                      />
                    </Row>
                    <Row label={t("subtitles.style.fadeEnabled")} hint={t("subtitles.hub.live.fadeHint")}>
                      <Switch
                        checked={subPrefs.fadeEnabled}
                        onChange={(fadeEnabled) => patchSubPrefs({ fadeEnabled })}
                        label={t("subtitles.style.fadeEnabled")}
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
                              {t("subtitles.hub.edit.cueCountMeta", { format: importedFile.format.toUpperCase(), count: importedCues.length })}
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
                          {t("subtitles.hub.import")}
                        </Button>
                      </>
                    ) : (
                      <>
                        <Download className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                        <div className="text-[13px] font-medium text-[var(--color-fg)]">{t("subtitles.hub.edit.importExistingTitle")}</div>
                        <div className="text-[11.5px] text-[var(--color-fg-subtle)]">{t("subtitles.hub.edit.importExistingHint")}</div>
                      </>
                    )}
                  </div>

                  <Group title={t("subtitles.hub.edit.batchGroup")}>
                    <Row label={t("subtitles.hub.edit.linkMedia")} hint={t("subtitles.hub.edit.linkMediaHint")}>
                      {editMedia ? (
                        <div className="flex items-center gap-1.5">
                          <span className="max-w-[116px] truncate text-xs text-[var(--color-fg-muted)]" title={editMedia.name}>
                            {editMedia.name}
                          </span>
                          <Button size="sm" variant="text" onClick={() => setEditMedia(null)}>
                            {t("subtitles.hub.edit.remove")}
                          </Button>
                        </div>
                      ) : (
                        <Button size="sm" variant="text" onClick={() => void pickEditMedia()}>
                          {t("subtitles.hub.edit.chooseFile")}
                        </Button>
                      )}
                    </Row>
                    <Row label={t("subtitles.hub.edit.globalOffset")} hint={t("subtitles.hub.edit.globalOffsetHint")}>
                      <div className="flex items-center gap-1">
                        <Button
                          size="sm"
                          variant="text"
                          disabled={importedCues.length === 0}
                          aria-label={t("subtitles.hub.edit.shiftEarlier100ms")}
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
                          aria-label={t("subtitles.hub.edit.shiftLater100ms")}
                          onClick={() => applyEditOffset(100)}
                          className="w-7 px-0"
                        >
                          <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                        </Button>
                      </div>
                    </Row>
                    <Row label={t("subtitles.hub.generate.smartFormat")} hint={t("subtitles.hub.edit.smartFormatHint")}>
                      <Button size="sm" variant="text" disabled={importedCues.length === 0} onClick={applyEditSmartFormat}>
                        {t("subtitles.hub.edit.apply")}
                      </Button>
                    </Row>
                    <Row label={t("subtitles.hub.edit.localRulesClean")} hint={t("subtitles.hub.edit.localRulesCleanHint")}>
                      <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                        {t("subtitles.hub.manage")}
                      </Button>
                      <Button size="sm" variant="text" disabled={importedCues.length === 0} onClick={applyEditLocalRules}>
                        {t("subtitles.hub.edit.clean")}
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
                          ariaLabel={t("subtitles.hub.generate.alignResultViewAria")}
                          tabs={[
                            { key: "script", label: t("subtitles.hub.generate.alignViewScript") },
                            { key: "optimized", label: t("subtitles.hub.generate.alignViewOptimized") },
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
                    <p className="text-[13px] text-[var(--color-fg-subtle)]">{t("subtitles.hub.generate.emptyHint")}</p>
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
                  extraAction={
                    recordCount > 0 ? (
                      <ExportMenuButton
                        variant="ghost"
                        placement="top"
                        formats={LIVE_SUBTITLE_EXPORT_FORMATS}
                        onSelect={(format) => void handleLiveExport(format)}
                      />
                    ) : undefined
                  }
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
                        {importedFile?.name ?? t("subtitles.hub.edit.fallbackTitle")}
                      </span>
                    }
                    headerRight={
                      <ExportMenuButton onSelect={(format) => void handleEditExport(format)} />
                    }
                    emptyMediaNotice={
                      <>
                        <span>{t("subtitles.hub.edit.emptyMediaNotice")}</span>
                        <Button size="sm" variant="text" onClick={() => void pickEditMedia()}>
                          {t("subtitles.hub.edit.linkMedia")}
                        </Button>
                      </>
                    }
                  />
                ) : (
                  <div className="flex h-full w-full flex-col items-center justify-center gap-3 text-center px-8">
                    <FileText className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                    <div className="space-y-1">
                      <p className="text-[13px] font-medium text-[var(--color-fg-muted)]">{t("subtitles.hub.edit.emptyTitle")}</p>
                      <p className="text-xs text-[var(--color-fg-subtle)]">{t("subtitles.hub.edit.emptyDesc")}</p>
                    </div>
                    <Button size="sm" variant="primary" onClick={() => void pickSubtitleFile()}>
                      <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                      <span>{t("subtitles.hub.edit.importFileBtn")}</span>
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
        title={t("subtitles.hub.generate.scriptAlign")}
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
              {t("subtitles.hub.done")}
            </Button>
          </>
        }
      >
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] px-5 py-2.5">
          <div className="flex items-center gap-1.5">
            <Button size="sm" onClick={() => void handleImportScript()}>
              <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>{t("subtitles.hub.import")}</span>
            </Button>
            <Button size="sm" onClick={() => void handlePasteScript()}>
              <ClipboardPaste className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>{t("subtitles.hub.paste")}</span>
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
            <span>{t("subtitles.hub.clear")}</span>
          </Button>
        </div>
        <textarea
          value={scriptText}
          onChange={(event) => setScriptText(event.target.value)}
          placeholder={t("subtitles.hub.script.placeholder")}
          className="select-text min-h-0 flex-1 resize-none border-0 bg-transparent px-5 py-4 text-[13.5px] leading-relaxed text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] focus:outline-none"
        />
      </Modal>

      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
      <SubtitleFilterModal open={filterModalOpen} onClose={() => setFilterModalOpen(false)} />
    </>
  );
}
