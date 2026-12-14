import { providerReady } from "@/features/models/providerModels";
import { useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import { Download } from "lucide-react";
import { useT } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { Tabs } from "@/components/ui/Tabs";
import { Group } from "@/components/ui/Group";
import { SectionHeader } from "@/components/ui/SectionHeader";
import { ExportMenuButton } from "@/components/transcription/ExportMenuButton";
import { SubtitleEditor } from "@/components/transcription/SubtitleEditor";
import { TimelineWeaveLoader } from "@/components/transcription/TimelineWeaveLoader";
import { copyText } from "@/lib/clipboard";
import {
  cancelAlignment,
  exportTranscriptionFile,
  openProviderSettings,
  pickScriptFile,
  splitScriptLines,
  startAlignment,
  transcriptionProvider,
} from "@/features/transcription/controller";
import {
  FileCard,
  type FileCardStatusTone,
  fileRecognitionIssue,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import {
  LOW_MATCH_THRESHOLD,
  editablePlainText,
  type ExportFormat,
} from "@/features/transcription/subtitles";
import { useProviderStore } from "@/store/useProviderStore";
import { useTranscriptionStore, type AlignResultView } from "@/store/useTranscriptionStore";

export function TranscriptAlignPanel() {
  const t = useT();
  const {
    params,
    alignFile,
    scriptText,
    alignStage,
    alignStatusText,
    alignErrorMessage,
    alignedLines,
    alignEditorCues,
    alignResultView,
    alignSaveMessage,
    setAlignFile,
    setScriptText,
    setRuntime,
  } = useTranscriptionStore(
    useShallow((s) => ({
      params: s.params,
      alignFile: s.alignFile,
      scriptText: s.scriptText,
      alignStage: s.alignStage,
      alignStatusText: s.alignStatusText,
      alignErrorMessage: s.alignErrorMessage,
      alignedLines: s.alignedLines,
      alignEditorCues: s.alignEditorCues,
      alignResultView: s.alignResultView,
      alignSaveMessage: s.alignSaveMessage,
      setAlignFile: s.setAlignFile,
      setScriptText: s.setScriptText,
      setRuntime: s.setRuntime,
    })),
  );
  const providers = useProviderStore((s) => s.profiles);
  const effectiveAsrId = useProviderStore((s) => s.effective("asr"));
  const asrProvider = transcriptionProvider(providers, effectiveAsrId, params.model);
  const hasApiKey = Boolean(asrProvider && providerReady(asrProvider, "asr"));

  const { pickState, message, loadFileInfo, pickFile } = useFilePick(setAlignFile, params.model);
  const fileIssue = fileRecognitionIssue(alignFile, params.model);
  const running = alignStage === "uploading" || alignStage === "recognizing" || alignStage === "aligning";
  const cancellable = alignStage === "uploading" || alignStage === "recognizing";
  // 本面板只在选中「按文稿对齐」时挂载，拖放只作用于它
  const dragActive = useFileDrop(loadFileInfo);

  const lineCount = useMemo(() => splitScriptLines(scriptText).length, [scriptText]);
  const stats = useMemo(() => {
    if (!alignedLines || alignedLines.length === 0) return null;
    const avg = alignedLines.reduce((sum, line) => sum + line.matchRatio, 0) / alignedLines.length;
    const low = alignedLines.filter((line) => line.matchRatio < LOW_MATCH_THRESHOLD || line.interpolated).length;
    const replaced = (alignEditorCues?.optimized || []).filter((cue) => cue.badge?.tone === "accent").length;
    return { avg, low, replaced };
  }, [alignedLines, alignEditorCues]);

  const currentCues = alignEditorCues ? alignEditorCues[alignResultView] : null;

  const updateCurrentCues = (next: NonNullable<typeof currentCues>) => {
    if (!alignEditorCues) return;
    setRuntime({ alignEditorCues: { ...alignEditorCues, [alignResultView]: next } });
  };

  const exportAlign = async (format: ExportFormat) => {
    if (!currentCues || currentCues.length === 0) {
      setRuntime({ alignSaveMessage: t("transcription.export.noCues") });
      return;
    }
    try {
      const path = await exportTranscriptionFile(format, currentCues, alignFile, {
        suffix: alignResultView === "optimized"
          ? t("transcription.align.exportSuffixOptimized")
          : t("transcription.align.exportSuffixScript"),
      });
      if (!path) return;
      setRuntime({ alignSaveMessage: t("transcription.export.saved", { path }) });
    } catch (error) {
      setRuntime({ alignSaveMessage: t("transcription.export.failed", { error: String(error) }) });
    }
  };

  const statusTone: FileCardStatusTone =
    alignStage === "completed" ? "ok" : alignStage === "error" ? "err" : running ? "running" : "idle";
  const cardStatusText =
    alignStatusText || (fileIssue
      ? t("transcription.fileStatus.reselect")
      : alignFile
        ? (lineCount > 0 ? t("transcription.align.statusReady") : t("transcription.align.statusNeedScript"))
        : t("transcription.align.statusEmpty"));

  return (
    <>
      <FileCard
        file={alignFile}
        model={params.model}
        dragActive={dragActive}
        disabled={pickState === "loading" || running}
        pickState={pickState}
        message={message}
        onPick={pickFile}
        statusTone={statusTone}
        statusText={cardStatusText}
        errorMessage={alignErrorMessage}
        description={t("transcription.align.fileDescription")}
        actions={
          <>
            <Button size="sm" onClick={pickFile} disabled={pickState === "loading" || running}>
              {t("transcription.action.reselect")}
            </Button>
            {!hasApiKey && (
              <Button size="sm" onClick={openProviderSettings}>
                {t("transcription.action.configureApiKey")}
              </Button>
            )}
            {cancellable ? (
              <Button size="sm" variant="danger" onClick={cancelAlignment}>
                {t("transcription.action.cancel")}
              </Button>
            ) : (
              <Button size="sm" variant="primary" onClick={() => void startAlignment()} disabled={!alignFile || Boolean(fileIssue) || lineCount === 0 || running}>
                {t("transcription.align.startAction")}
              </Button>
            )}
          </>
        }
      />

      {running && <TimelineWeaveLoader label={alignStatusText || t("transcription.align.statusAligning")} className="py-10" />}

      <Group
        title={t("transcription.align.scriptTitle")}
        right={
          <Button
            size="sm"
            variant="text"
            disabled={running}
            onClick={() => void pickScriptFile().catch((error) => setRuntime({ alignErrorMessage: String(error) }))}
          >
            <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            {t("transcription.align.importScript")}
          </Button>
        }
      >
        <textarea
          aria-label={t("transcription.align.scriptTitle")}
          value={scriptText}
          onChange={(event) => setScriptText(event.target.value)}
          disabled={running}
          placeholder={t("transcription.align.scriptPlaceholder")}
          className="block min-h-44 w-full resize-y rounded-[var(--radius-sm)] bg-transparent py-3 text-sm leading-7 text-[var(--color-fg-muted)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] disabled:opacity-60"
        />
      </Group>

      {alignEditorCues && (
        <section className="flex flex-col gap-2">
          <SectionHeader
            title={t("transcription.align.resultTitle")}
            right={
              <Tabs<AlignResultView>
                variant="view"
                ariaLabel={t("transcription.align.resultViewAria")}
                tabs={[
                  { key: "script", label: t("transcription.align.tabScript") },
                  {
                    key: "optimized",
                    label: stats && stats.replaced > 0
                      ? t("transcription.align.tabOptimizedCount", { count: stats.replaced })
                      : t("transcription.align.tabOptimized"),
                  },
                ]}
                active={alignResultView}
                onChange={(value) => setRuntime({ alignResultView: value })}
              />
            }
          />
          <p className="px-0.5 text-xs leading-relaxed text-[var(--color-fg-muted)]">
            {alignResultView === "script" ? (
              <>
                {t("transcription.align.statsScriptSummary", {
                  lines: alignedLines?.length ?? 0,
                  percent: stats ? Math.round(stats.avg * 100) : 0,
                })}
                {stats && stats.low > 0 && (
                  <span className="text-[var(--color-warn)]">
                    {t("transcription.align.statsScriptLow", { count: stats.low })}
                  </span>
                )}
                {t("transcription.align.statsPeriod")}
              </>
            ) : stats && stats.replaced > 0 ? (
              <>
                {t("transcription.align.statsOptimizedPrefix")}
                <span className="text-[var(--color-accent-text)]">{t("transcription.align.statsOptimizedBadge")}</span>
                {t("transcription.align.statsOptimizedSuffix", { count: stats.replaced })}
              </>
            ) : (
              t("transcription.align.statsOptimizedNone")
            )}
          </p>

          <SubtitleEditor
            mediaPath={alignFile?.path ?? null}
            cues={currentCues ?? []}
            onCuesChange={updateCurrentCues}
            footer={
              <>
                <Button size="sm" onClick={() => copyText(editablePlainText(currentCues ?? []))}>
                  {t("transcription.action.copyText")}
                </Button>
                <ExportMenuButton
                  disabled={!currentCues || currentCues.length === 0}
                  onSelect={(format) => void exportAlign(format)}
                />
              </>
            }
          />

          {alignSaveMessage && <p className="px-0.5 text-xs text-[var(--color-fg-subtle)]" role="status">{alignSaveMessage}</p>}
        </section>
      )}
    </>
  );
}
