import { providerReady } from "@/features/models/providerModels";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { useT, type MessageKey } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { CheckField } from "@/components/ui/Field";
import { Group, Reveal, Row, ROW_CONTROL_W, SliderRow, SubRows } from "@/components/ui/Group";
import { Input } from "@/components/ui/Input";
import { SectionHeader } from "@/components/ui/SectionHeader";
import { Switch } from "@/components/ui/Switch";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { AiOptimizeButton, SubtitleOptimizeModelRow } from "@/components/transcription/AiOptimizeButton";
import { ExportMenuButton } from "@/components/transcription/ExportMenuButton";
import { LocalOptimizeButton } from "@/components/transcription/LocalOptimizeButton";
import { SubtitleEditor } from "@/components/transcription/SubtitleEditor";
import { TimelineWeaveLoader } from "@/components/transcription/TimelineWeaveLoader";
import { copyText } from "@/lib/clipboard";
import { CMD, cmd, type TranscriptSummary } from "@/lib/tauri";
import {
  cancelTranscription,
  currentCustomTerms,
  exportTranscriptionFile,
  openProviderSettings,
  startTranscription,
  transcriptionProvider,
  updateSubtitleFormat,
} from "@/features/transcription/controller";
import {
  FileCard,
  type FileCardStatusTone,
  fileRecognitionIssue,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import { applyLocalRulesToPlainText } from "@/features/transcription/localOptimize";
import {
  DEFAULT_SUBTITLE_MAX_WIDTH,
  editablePlainText,
  plainText,
  speakerText,
  type ExportFormat,
} from "@/features/transcription/subtitles";
import { normalizeStoredParams, parseSpeakerCount, useTranscriptionParamsSync } from "@/features/transcription/paramsSync";
import { FILE_ASR_MODEL_OPTIONS, supportsAlignmentTimestamps } from "@/features/asr/modelOptions";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { useAsrUsageIssue, useInUsagePage, useOfferedAsrOptions } from "@/features/models/usage";
import { MeetingPanel } from "@/views/transcription/MeetingPanel";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useProviderStore } from "@/store/useProviderStore";
import { notify, notifyError } from "@/store/useToastStore";
import {
  useTranscriptionStore,
  type TranscriptionParams,
  type TranscriptionResult,
} from "@/store/useTranscriptionStore";

const LANGUAGE_OPTIONS: ReadonlyArray<{ value: string; labelKey: MessageKey }> = [
  { value: "zh", labelKey: "transcription.settings.lang.zh" },
  { value: "en", labelKey: "transcription.settings.lang.en" },
  { value: "ja", labelKey: "transcription.settings.lang.ja" },
];

const TRANSCRIPTION_SCENES = ["transcription"];

/** 转写识别模型。参数存在默认识别供应商的配置里；在「用途」页修改时转写页未打开，直接写回那里。label 是「用途」页里按功能名显示的行名。 */
/** `forSubtitles` 用于生成字幕与文稿对齐：只列有逐字时间的模型，当前选中的始终保留并提示。 */
export function TranscriptionModelRow({ label, forSubtitles = false }: { label?: string; forSubtitles?: boolean } = {}) {
  const t = useT();
  useModelCatalogRevision();
  const params = useTranscriptionStore((s) => s.params);
  const setParams = useTranscriptionStore((s) => s.setParams);
  const asrProvider = useProviderStore((s) => s.profiles.find((profile) => profile.id === s.effective("asr")));
  const updateProviderConfig = useProviderStore((s) => s.updateConfig);
  const inUsagePage = useInUsagePage();
  const [error, setError] = useState("");
  const stored = normalizeStoredParams(asrProvider?.config?.transcription);
  const model = inUsagePage ? stored.model : params.model;
  const options = useOfferedAsrOptions(
    forSubtitles
      ? FILE_ASR_MODEL_OPTIONS.filter((option) => option.value === model || supportsAlignmentTimestamps(option.value))
      : FILE_ASR_MODEL_OPTIONS,
    model,
  );
  const issue = useAsrUsageIssue(model, TRANSCRIPTION_SCENES);
  const change = (value: string) => {
    // 在这里选和在「用途」里选是同一项设置，两边都写回默认值。
    setParams({ model: value });
    if (!asrProvider) {
      setError(t("transcription.settings.noAsrProvider"));
      return;
    }
    setError("");
    updateProviderConfig(asrProvider.id, { transcription: { ...stored, model: value } })
      .catch((reason: unknown) => setError(t("transcription.settings.saveFailed", { error: String(reason) })));
  };
  return (
    <Row
      label={label ?? t("transcription.settings.asrModelLabel")}
      controlId="transcription-asr-model"
      hint={t("transcription.settings.asrModelHint")}
      message={error
        ? <span role="alert" className="text-[var(--color-err)]">{error}</span>
        : issue ?? (model && !supportsAlignmentTimestamps(model) && (
            <span role="status">{t("transcription.settings.noWordTimestampsWarn")}</span>
          ))}
    >
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="transcription-asr-model"
          value={model}
          options={options}
          panelLabel={t("transcription.settings.asrPickerLabel")}
          onChange={change}
        />
      </div>
    </Row>
  );
}

/**
 * 识别设置的读取与回写：参数存在默认识别供应商的配置里。用到识别参数的页面（转写、生成字幕）各自调用。
 */
export function useTranscriptionSettings() {
  const params = useTranscriptionStore((s) => s.params);
  const replaceParams = useTranscriptionStore((s) => s.replaceParams);
  const setRuntime = useTranscriptionStore((s) => s.setRuntime);
  const providers = useProviderStore((s) => s.profiles);
  const effectiveAsrId = useProviderStore((s) => s.effective("asr"));
  const loadProviders = useProviderStore((s) => s.load);
  const updateProviderConfig = useProviderStore((s) => s.updateConfig);
  const asrProvider = providers.find((profile) => profile.id === effectiveAsrId);

  useEffect(() => {
    if (useProviderStore.getState().profiles.length === 0) void loadProviders();
  }, [loadProviders]);

  const saveParams = useCallback(
    async (next: TranscriptionParams) => {
      if (!asrProvider) return;
      await updateProviderConfig(asrProvider.id, { transcription: next });
    },
    [asrProvider, updateProviderConfig],
  );
  const reportSave = useCallback(
    (saveMessage: string) => setRuntime({ saveMessage }),
    [setRuntime],
  );

  useTranscriptionParamsSync({
    stored: asrProvider?.config?.transcription,
    params,
    enabled: !!asrProvider,
    replaceParams,
    save: saveParams,
    onMessage: reportSave,
  });

  const modelProvider = transcriptionProvider(providers, effectiveAsrId, params.model);
  return { hasApiKey: Boolean(modelProvider && providerReady(modelProvider, "asr")) };
}

/**
 * 选文件并识别。转写出文字稿，生成字幕出可编辑的字幕；两处共用同一个文件与识别结果，
 * 在一处识别过，另一处直接看到结果。
 */
export function FileRecognitionPanel({ output }: { output: "text" | "subtitles" }) {
  const t = useT();
  useModelCatalogRevision();
  const {
    params,
    subtitleFormat,
    selectedFile,
    stage,
    statusText,
    errorMessage,
    result,
    editorCues,
    saveMessage,
    summary,
    jobId,
    setSelectedFile,
    setAudioPauses,
    setRuntime,
  } = useTranscriptionStore(
    useShallow((s) => ({
      params: s.params,
      subtitleFormat: s.subtitleFormat,
      selectedFile: s.selectedFile,
      stage: s.stage,
      statusText: s.statusText,
      errorMessage: s.errorMessage,
      result: s.result,
      editorCues: s.editorCues,
      saveMessage: s.saveMessage,
      summary: s.summary,
      jobId: s.jobId,
      setSelectedFile: s.setSelectedFile,
      setAudioPauses: s.setAudioPauses,
      setRuntime: s.setRuntime,
    })),
  );
  const { hasApiKey } = useTranscriptionSettings();
  const localRules = useDictPrefs((state) => state.prefs.localRules);
  const [rulesModalOpen, setRulesModalOpen] = useState(false);
  const running = stage === "uploading" || stage === "recognizing";
  const { pickState, message, loadFileInfo, pickFile } = useFilePick(setSelectedFile, params.model);
  const fileIssue = fileRecognitionIssue(selectedFile, params.model);
  const dragActive = useFileDrop(loadFileInfo);
  const textResult = useMemo(() => {
    const raw = plainText(result, { smartFormat: subtitleFormat.smartFormat, customTerms: currentCustomTerms() });
    return subtitleFormat.localRulesEnabled ? applyLocalRulesToPlainText(raw, localRules) : raw;
  }, [result, subtitleFormat.smartFormat, subtitleFormat.localRulesEnabled, localRules]);

  const exportFile = async (format: ExportFormat) => {
    const cues = editorCues ?? [];
    if (output === "subtitles" && cues.length === 0) {
      notify(t("transcription.export.noCuesNotify"));
      return;
    }
    try {
      const path = await exportTranscriptionFile(format, cues, selectedFile, {
        plainOverride: output === "text" && format === "txt" ? textResult : undefined,
      });
      if (!path) return;
      notify(t("transcription.export.saved", { path }));
    } catch (error) {
      notifyError(t("transcription.export.failed", { error: String(error) }));
    }
  };

  const statusTone: FileCardStatusTone =
    stage === "completed" ? "ok" : stage === "error" ? "err" : running ? "running" : "idle";
  const cardStatusText =
    statusText || (fileIssue
      ? t("transcription.fileStatus.reselect")
      : selectedFile
        ? t("transcription.fileStatus.ready")
        : t("transcription.fileStatus.waiting"));

  return (
    <>
      {output === "subtitles" && (
        <Group>
          <TranscriptionModelRow forSubtitles />
          <SubtitleOptimizeModelRow label={t("transcription.subtitles.aiOptimizeModelLabel")} />
          <Row label={t("transcription.subtitles.smartFormatLabel")} hint={t("transcription.subtitles.smartFormatHint")}>
            <Switch
              checked={subtitleFormat.smartFormat}
              onChange={(smartFormat) => updateSubtitleFormat({ smartFormat })}
              label={t("transcription.subtitles.smartFormatLabel")}
            />
          </Row>
          <Reveal open={subtitleFormat.smartFormat}>
            <SubRows>
              <SliderRow
                label={t("transcription.subtitles.maxWidthLabel")}
                hint={t("transcription.subtitles.maxWidthHint")}
                min={12}
                max={32}
                step={1}
                defaultValue={DEFAULT_SUBTITLE_MAX_WIDTH}
                value={subtitleFormat.maxWidth}
                format={(value) => t("transcription.subtitles.maxWidthUnit", { value })}
                onChange={(maxWidth) => updateSubtitleFormat({ maxWidth })}
              />
              <Row label={t("transcription.subtitles.stripPunctLabel")} hint={t("transcription.subtitles.stripPunctHint")}>
                <Switch
                  checked={subtitleFormat.stripTrailingPunctuation}
                  onChange={(stripTrailingPunctuation) => updateSubtitleFormat({ stripTrailingPunctuation })}
                  label={t("transcription.subtitles.stripPunctLabel")}
                />
              </Row>
            </SubRows>
          </Reveal>
          <Row label={t("transcription.subtitles.localRulesLabel")} hint={t("transcription.subtitles.localRulesHint")}>
            <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
              {t("transcription.action.manage")}
            </Button>
            <Switch
              checked={subtitleFormat.localRulesEnabled}
              onChange={(localRulesEnabled) => updateSubtitleFormat({ localRulesEnabled })}
              label={t("transcription.subtitles.localRulesLabel")}
            />
          </Row>
        </Group>
      )}
      <FileCard
        file={selectedFile}
        model={params.model}
        dragActive={dragActive}
        disabled={pickState === "loading" || running}
        pickState={pickState}
        message={message}
        onPick={pickFile}
        statusTone={statusTone}
        statusText={cardStatusText}
        errorMessage={errorMessage}
        hint={stage !== "completed" ? saveMessage : undefined}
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
            {running ? (
              <Button size="sm" variant="danger" onClick={cancelTranscription}>
                {t("transcription.action.cancel")}
              </Button>
            ) : (
              <Button size="sm" variant="primary" onClick={startTranscription} disabled={!selectedFile || Boolean(fileIssue)}>
                {t("transcription.action.startTranscribe")}
              </Button>
            )}
          </>
        }
      />

      {running && <TimelineWeaveLoader label={statusText || t("transcription.status.processing")} className="py-10" />}

      {result && output === "text" && (
        <section className="flex flex-col gap-2">
          <SectionHeader title={t("transcription.result.title")} />
          <Group>
            <textarea
              readOnly
              aria-label={t("transcription.result.textAria")}
              value={textResult}
              className="block min-h-72 w-full resize-y bg-transparent py-3 text-sm leading-7 text-[var(--color-fg-muted)] outline-none"
            />
            <div className="flex min-h-[var(--row-h)] items-center justify-between gap-3">
              <span className="min-w-0 truncate text-xs text-[var(--color-fg-subtle)]" role="status">{saveMessage}</span>
              <span className="flex items-center gap-2">
                <Button size="sm" onClick={() => copyText(textResult)}>
                  {t("transcription.action.copyText")}
                </Button>
                <ExportMenuButton
                  formats={supportsAlignmentTimestamps(params.model) ? ["txt", "srt", "vtt", "lrc"] : ["txt"]}
                  onSelect={(format) => void exportFile(format)}
                />
              </span>
            </div>
          </Group>
        </section>
      )}
      {result && output === "subtitles" && (
        <section className="flex flex-col gap-2">
          <SectionHeader title={t("transcription.subtitles.sectionTitle")} />
          <SubtitleEditor
            mediaPath={selectedFile?.path ?? null}
            cues={editorCues ?? []}
            onCuesChange={(next) => setRuntime({ editorCues: next })}
            undoScopeKey={`${selectedFile?.path ?? ""}:${jobId}:subtitles`}
            onPausesDetected={setAudioPauses}
            headerRight={
              <>
                <LocalOptimizeButton />
                <AiOptimizeButton />
              </>
            }
            footer={
              <>
                <Button size="sm" onClick={() => copyText(editablePlainText(editorCues ?? []))}>
                  {t("transcription.action.copyText")}
                </Button>
                <ExportMenuButton
                  disabled={!editorCues || editorCues.length === 0}
                  onSelect={(format) => void exportFile(format)}
                />
              </>
            }
          />
          {saveMessage && <p className="px-0.5 text-xs text-[var(--color-fg-subtle)]" role="status">{saveMessage}</p>}
        </section>
      )}
      {result && output === "text" && jobId && <SummarySection key={jobId} jobId={jobId} result={result} summary={summary} />}
      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
    </>
  );
}

/** 转写页内容区；当前显示哪一部分由转写 store 的 tab 决定。 */
export function TranscriptionView() {
  const t = useT();
  const { tab, params, saveMessage, setParams } = useTranscriptionStore(
    useShallow((s) => ({
      tab: s.tab,
      params: s.params,
      saveMessage: s.saveMessage,
      setParams: s.setParams,
    })),
  );
  useTranscriptionSettings();
  const { languageHints } = params;

  const toggleLanguageHint = (value: string) => {
    const next = languageHints.includes(value)
      ? languageHints.filter((item) => item !== value)
      : [...languageHints, value];
    setParams({ languageHints: next });
  };

  return (
    <InspectorBody>
      {tab === "transcribe" ? (
        <FileRecognitionPanel output="text" />
      ) : tab === "meeting" ? (
        <MeetingPanel />
      ) : (
        <>
          <Group>
            <TranscriptionModelRow />
            <Row label={t("transcription.settings.languageHintsLabel")} hint={t("transcription.settings.languageHintsHint")}>
              <div className="flex flex-wrap justify-end gap-x-4 gap-y-2">
                <CheckField checked={languageHints.length === 0} onChange={() => setParams({ languageHints: [] })}>
                  {t("transcription.settings.auto")}
                </CheckField>
                {LANGUAGE_OPTIONS.map((lang) => (
                  <CheckField key={lang.value} checked={languageHints.includes(lang.value)} onChange={() => toggleLanguageHint(lang.value)}>
                    {t(lang.labelKey)}
                  </CheckField>
                ))}
              </div>
            </Row>
          </Group>

          <Group title={t("transcription.settings.speakersGroup")}>
            <Row label={t("transcription.settings.diarizationLabel")} hint={t("transcription.settings.diarizationHint")}>
              <Switch checked={params.diarizationEnabled} onChange={(checked) => setParams({ diarizationEnabled: checked })} label={t("transcription.settings.diarizationLabel")} />
            </Row>
            <Row label={t("transcription.settings.speakerCountLabel")} controlId="transcription-speaker-count" hint={t("transcription.settings.speakerCountHint")} disabled={!params.diarizationEnabled}>
              <Input
                id="transcription-speaker-count"
                className="w-32"
                type="number"
                min={2}
                max={100}
                disabled={!params.diarizationEnabled}
                value={params.speakerCount ?? ""}
                onChange={(event) => setParams({ speakerCount: parseSpeakerCount(event.target.value) })}
                placeholder={t("transcription.settings.auto")}
              />
            </Row>
          </Group>

          {saveMessage && <p className="px-0.5 text-xs text-[var(--color-fg-subtle)]" role="status">{saveMessage}</p>}
        </>
      )}
    </InspectorBody>
  );
}

/** 用默认大模型把带说话人的识别结果整理成会议纪要；生成在后端进行，结果也存在后端。 */
function SummarySection({
  jobId,
  result,
  summary,
}: {
  jobId: string;
  result: TranscriptionResult;
  summary: TranscriptSummary | null;
}) {
  const t = useT();
  const [error, setError] = useState("");
  // 纪要属于生成它的识别任务，换了识别结果就不再显示。
  const mine = summary?.jobId === jobId ? summary : null;
  const running = mine?.running ?? false;
  const generate = () => {
    setError("");
    cmd(CMD.summarizeTranscript, { jobId, text: speakerText(result) }).catch((reason: unknown) => setError(String(reason)));
  };
  const shownError = error || mine?.error || "";
  return (
    <section className="flex flex-col gap-2">
      <SectionHeader
        title={t("transcription.summary.sectionTitle")}
        right={<Button size="sm" variant="text" disabled={running} onClick={generate}>{running ? t("transcription.summary.generating") : mine?.text ? t("transcription.summary.regenerate") : t("transcription.summary.generate")}</Button>}
      />
      {shownError && <p role="alert" className="px-0.5 text-xs text-[var(--color-err)]">{shownError}</p>}
      {mine?.text && (
        <Group>
          <textarea
            readOnly
            aria-label={t("transcription.summary.textareaAria")}
            value={mine.text}
            className="block min-h-48 w-full resize-y bg-transparent py-3 text-sm leading-7 text-[var(--color-fg-muted)] outline-none"
          />
          <div className="flex min-h-[var(--row-h)] items-center justify-end">
            <Button size="sm" onClick={() => copyText(mine.text)}>{t("transcription.summary.copy")}</Button>
          </div>
        </Group>
      )}
    </section>
  );
}
