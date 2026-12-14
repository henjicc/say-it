import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Brain, Check, Clipboard, Globe2, Pencil, RefreshCw, Search, Square, Trash2, Volume2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input, Select, Textarea } from "@/components/ui/Input";
import { PageHeader } from "@/components/ui/PageHeader";
import { UsageSummaryLine } from "@/views/history/UsageSummaryLine";
import { Group, Row } from "@/components/ui/Group";
import { useConfirm } from "@/components/ui/useConfirm";
import { formatLocaleDateTime, formatLocaleNumber, useI18n } from "@/i18n";
import { CMD, EVT, cmd, type HistoryEntry, type HistoryPage, type LearningOverview, type LearningRule } from "@/lib/tauri";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { fetchQuery, useCachedQuery, type Query } from "@/hooks/useCachedQuery";
import { useUiStore } from "@/store/useUiStore";
import { notify, notifyError } from "@/store/useToastStore";
import { DEFAULT_HOTWORD_WEIGHT, MAX_HOTWORDS, useCustomizationStore } from "@/store/useCustomizationStore";

import {
  HISTORY_PAGE_SIZE as PAGE_SIZE,
  historyFirstPageQuery,
  historyLearningQuery,
  historyPageQuery,
} from "@/features/app/pageQueries";

export { historyFirstPageQuery, historyLearningQuery };

function taskLabel(kind: HistoryEntry["taskKind"], t: ReturnType<typeof useI18n>["t"]) {
  const map = {
    dictation: t("settings.historyView.task.dictation"),
    translateSpeech: t("settings.historyView.task.translateSpeech"),
    editSelection: t("settings.historyView.task.editSelection"),
    ask: t("settings.historyView.task.ask"),
  } as const;
  return map[kind] || kind;
}

function statusLabel(status: HistoryEntry["status"], t: ReturnType<typeof useI18n>["t"]) {
  const map = {
    recognized: t("settings.historyView.status.recognized"),
    processed: t("settings.historyView.status.processed"),
    succeeded: t("settings.historyView.status.succeeded"),
    failed: t("settings.historyView.status.failed"),
    cancelled: t("settings.historyView.status.cancelled"),
  } as const;
  return map[status] || status;
}

function finalTextLabel(entry: HistoryEntry, t: ReturnType<typeof useI18n>["t"]) {
  if (entry.learningStatus === "active") return t("settings.historyView.finalText.learned");
  if (entry.learningStatus === "candidate") return t("settings.historyView.finalText.candidate");
  if (entry.learningStatus === "pending") {
    return entry.finalTextConfidence === "medium"
      ? t("settings.historyView.finalText.pendingConfirm")
      : t("settings.historyView.finalText.captured");
  }
  if (entry.learningStatus === "rejected") return t("settings.historyView.finalText.rejected");
  if (entry.finalTextConfidence === "confirmed") return t("settings.historyView.finalText.confirmed");
  if (entry.finalTextConfidence === "high") return t("settings.historyView.finalText.captured");
  if (entry.finalTextConfidence === "medium") return t("settings.historyView.finalText.pendingConfirm");
  return "";
}

function finalTextSourceLabel(source: HistoryEntry["finalTextSource"], t: ReturnType<typeof useI18n>["t"]) {
  const map = {
    keyboard: t("settings.historyView.source.keyboard"),
    click: t("settings.historyView.source.click"),
    autoEnter: t("settings.historyView.source.autoEnter"),
    manual: t("settings.historyView.source.manual"),
  } as const;
  return map[source || "keyboard"];
}

function correctionKindLabel(kind: NonNullable<HistoryEntry["correctionKind"]>, t: ReturnType<typeof useI18n>["t"]) {
  const map = {
    lexical: t("settings.historyView.correction.lexical"),
    punctuation: t("settings.historyView.correction.punctuation"),
    format: t("settings.historyView.correction.format"),
    style: t("settings.historyView.correction.style"),
    rewrite: t("settings.historyView.correction.rewrite"),
    sensitive: t("settings.historyView.correction.sensitive"),
    unknown: t("settings.historyView.correction.unknown"),
  } as const;
  return map[kind];
}

function primaryText(entry: HistoryEntry) {
  return entry.finalText || entry.outputText || entry.sourceText;
}

const EMPTY_OVERVIEW: LearningOverview = {
  observationEnabled: false,
  learningEnabled: false,
  cloudContextEnabled: false,
  pendingCount: 0,
  activeRuleCount: 0,
  eligibleSampleCount: 0,
  eligibleEntryCount: 0,
  summaryAvailable: false,
  structuredStatistics: {},
};

export function HistoryView() {
  const { t, locale } = useI18n();
  const { confirm, dialog } = useConfirm();
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [status, setStatus] = useState("");
  const [taskKind, setTaskKind] = useState("");
  const [offset, setOffset] = useState(0);
  const [generating, setGenerating] = useState(false);
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [playingId, setPlayingId] = useState<string | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const openSettings = useUiStore((state) => state.openSettings);
  const hotwords = useCustomizationStore((state) => state.prefs.hotwords);
  const patchCustomization = useCustomizationStore((state) => state.patch);

  useEffect(() => {
    if (search === debouncedSearch) return;
    if (!search) {
      setDebouncedSearch("");
      setOffset(0);
      return;
    }
    const timer = window.setTimeout(() => {
      setDebouncedSearch(search);
      setOffset(0);
    }, 200);
    return () => window.clearTimeout(timer);
  }, [search, debouncedSearch]);

  const params = { search: debouncedSearch, status, taskKind, offset };
  const pageQuery = useCachedQuery(historyPageQuery(params));
  // 「筛选结果」那一份可能是上一个搜索词的；对得上当前条件才算读到了。
  const current = pageQuery.data?.params === JSON.stringify(params) ? pageQuery.data.page : undefined;
  const learningQuery = useCachedQuery(historyLearningQuery);
  // 换筛选条件或翻页时，新结果到之前继续显示上一页，不闪成空列表。
  const shownPage = useRef<HistoryPage | undefined>(undefined);
  if (current) shownPage.current = current;
  const page = current ?? shownPage.current ?? { items: [], total: 0, recoveryNotice: null };
  const loaded = Boolean(current);
  const overview = learningQuery.data?.overview ?? EMPTY_OVERVIEW;
  const rules = learningQuery.data?.rules ?? [];
  const loadError = pageQuery.error || learningQuery.error;
  useEffect(() => {
    if (loadError) notifyError(loadError);
  }, [loadError]);

  // 记录变了：当前这页、学习概况都重读；正在看筛选结果时首页也作废，回到首页不会先露出旧内容。
  const filtered = pageQuery.data !== undefined && historyPageQuery(params).key !== historyFirstPageQuery.key;
  const load = useCallback(async () => {
    await Promise.all([
      pageQuery.refresh(),
      learningQuery.refresh(),
      filtered ? fetchQuery(historyFirstPageQuery, true).then(() => undefined) : undefined,
    ]);
  }, [pageQuery.refresh, learningQuery.refresh, filtered]);

  const playSeqRef = useRef(0);
  const unmountedRef = useRef(false);
  const playingIdRef = useRef<string | null>(null);

  const stopAudio = useCallback(() => {
    playSeqRef.current += 1;
    playingIdRef.current = null;
    const player = audioRef.current;
    if (player) {
      player.onended = null;
      player.onerror = null;
      player.pause();
      player.removeAttribute("src");
      player.load();
    }
    setPlayingId(null);
  }, []);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      stopAudio();
    };
  }, [stopAudio]);

  useTauriEvent(EVT.historyChanged, (payload?: { kind?: string; id?: string }) => {
    if (payload?.kind === "cleared" || (payload?.kind === "deleted" && payload.id && payload.id === playingIdRef.current)) {
      stopAudio();
    }
    void load();
  });
  useEffect(() => setOffset(0), [debouncedSearch, status, taskKind]);

  const range = useMemo(() => {
    if (!loaded && !shownPage.current) return "";
    if (!page.total) return t("settings.historyView.emptyCount");
    return t("settings.historyView.range", {
      start: formatLocaleNumber(offset + 1, undefined, locale),
      end: formatLocaleNumber(Math.min(offset + PAGE_SIZE, page.total), undefined, locale),
      total: formatLocaleNumber(page.total, undefined, locale),
    });
  }, [loaded, offset, page.total, t, locale]);

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      notify(t("settings.historyView.copied"));
    } catch (error) {
      notify(t("settings.historyView.copyFailed", { error: String(error) }), "err");
    }
  }

  async function save(entry: HistoryEntry) {
    try {
      await cmd(CMD.confirmHistoryFinalText, { id: entry.id, finalText: draft });
      setEditing(null);
    } catch (error) {
      notifyError(error);
    }
  }

  async function confirmObserved(entry: HistoryEntry) {
    if (!entry.finalText) return;
    try {
      await cmd(CMD.confirmHistoryFinalText, { id: entry.id, finalText: entry.finalText });
    } catch (error) {
      notifyError(error);
    }
  }

  async function discardObserved(entry: HistoryEntry) {
    try {
      await cmd(CMD.discardHistoryFinalText, { id: entry.id });
    } catch (error) {
      notifyError(error);
    }
  }

  async function confirmLearning(entry: HistoryEntry) {
    try {
      await cmd(CMD.confirmHistoryLearning, { id: entry.id, scope: "app" });
    } catch (error) {
      notifyError(error);
    }
  }

  async function rejectLearning(entry: HistoryEntry) {
    try {
      await cmd(CMD.rejectHistoryLearning, { id: entry.id });
    } catch (error) {
      notifyError(error);
    }
  }

  async function changeRuleScope(rule: LearningRule) {
    try {
      const scope = rule.scope === "global" ? "app" : "global";
      await cmd(CMD.setLearningRuleScope, { id: rule.id, scope });
      await load();
    } catch (error) {
      notifyError(error);
    }
  }

  async function removeRule(rule: LearningRule) {
    if (
      !(await confirm({
        title: t("settings.historyView.deleteRuleTitle"),
        message: t("settings.historyView.deleteRuleMessage", { before: rule.beforeText, after: rule.afterText }),
        confirmLabel: t("settings.historyView.delete"),
      }))
    ) {
      return;
    }
    try {
      await cmd(CMD.deleteLearningRule, { id: rule.id });
      await load();
    } catch (error) {
      notifyError(error);
    }
  }

  async function toggleRule(rule: LearningRule) {
    try {
      const enabled = rule.status === "disabled";
      await cmd(CMD.setLearningRuleEnabled, { id: rule.id, enabled });
      await load();
    } catch (error) {
      notifyError(error);
    }
  }

  async function acceptHotwordSuggestion(rule: LearningRule) {
    const text = rule.afterText.trim();
    if (!text || hotwords.some((item) => item.text.trim().toLocaleLowerCase() === text.toLocaleLowerCase())) {
      notify(t("settings.historyView.hotwordExists"));
      return;
    }
    if (hotwords.length >= MAX_HOTWORDS) {
      notify(t("settings.historyView.hotwordLimit"));
      return;
    }
    try {
      await patchCustomization({ hotwords: [...hotwords, { text, weight: DEFAULT_HOTWORD_WEIGHT }] });
      notify(t("settings.historyView.hotwordAdded", { word: text }));
    } catch (error) {
      notifyError(error);
    }
  }

  async function generateSummary() {
    if (
      !(await confirm({
        title: t("settings.historyView.generateSummaryTitle"),
        message: t("settings.historyView.generateSummaryMessage"),
        confirmLabel: t("settings.historyView.generateSummaryConfirm"),
        danger: false,
      }))
    ) {
      return;
    }
    setGenerating(true);
    try {
      await cmd(CMD.generatePreferenceSummary, { scope: "global", providerId: "default", allowCloud: true });
      await load();
    } catch (error) {
      notifyError(error);
    } finally {
      setGenerating(false);
    }
  }

  async function confirmSummary() {
    if (!overview.draftProfile) return;
    try {
      await cmd(CMD.confirmPreferenceSummary, { id: overview.draftProfile.id });
    } catch (error) {
      notifyError(error);
    }
  }

  function openLearningSettings() {
    openSettings("history");
  }

  async function toggleAudio(entry: HistoryEntry) {
    if (playingId === entry.id) {
      stopAudio();
      return;
    }
    stopAudio();
    const seq = ++playSeqRef.current;
    let errorReported = false;
    try {
      const path = await cmd<string>(CMD.getHistoryAudioPath, { id: entry.id });
      if (unmountedRef.current || seq !== playSeqRef.current) return;
      const player = audioRef.current ?? new Audio();
      audioRef.current = player;
      player.onended = () => {
        if (seq !== playSeqRef.current) return;
        playingIdRef.current = null;
        setPlayingId(null);
      };
      player.onerror = () => {
        if (seq !== playSeqRef.current || errorReported) return;
        errorReported = true;
        playingIdRef.current = null;
        setPlayingId(null);
        notify(t("settings.historyView.audioPlayFailed"), "err");
      };
      player.src = convertFileSrc(path);
      playingIdRef.current = entry.id;
      setPlayingId(entry.id);
      await player.play();
    } catch (error) {
      if (unmountedRef.current || seq !== playSeqRef.current) return;
      playingIdRef.current = null;
      setPlayingId(null);
      if (!errorReported) {
        errorReported = true;
        notifyError(error);
      }
    }
  }

  async function remove(id: string) {
    if (
      !(await confirm({
        title: t("settings.historyView.deleteEntryTitle"),
        message: t("settings.historyView.deleteEntryMessage"),
        confirmLabel: t("settings.historyView.delete"),
      }))
    ) {
      return;
    }
    try {
      if (playingId === id) stopAudio();
      await cmd(CMD.deleteHistoryEntry, { id });
    } catch (error) {
      notifyError(error);
    }
  }

  async function retry(id: string) {
    try {
      await cmd(CMD.retryHistoryInjection, { id });
      notify(t("settings.historyView.reinjected"));
    } catch (error) {
      notifyError(error);
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <PageHeader
        title={t("settings.historyView.title")}
        description={t("settings.historyView.description")}
        actions={<Button size="sm" onClick={openLearningSettings}>{t("settings.historyView.openSettings")}</Button>}
      />
      <UsageSummaryLine />
      {page.recoveryNotice && (
        <p role="alert" className="rounded-[var(--radius-md)] border border-[var(--color-warn)]/40 bg-[var(--color-warn)]/10 px-3.5 py-3 text-[13px] text-[var(--color-fg)]">
          {page.recoveryNotice}
        </p>
      )}
      <Group title={t("settings.historyView.learningGroup")}>
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 py-3 text-xs text-[var(--color-fg-subtle)]">
          <Brain className="h-3.5 w-3.5" aria-hidden />
          <span>{t("settings.historyView.activeRulesCount", { count: formatLocaleNumber(overview.activeRuleCount, undefined, locale) })}</span>
          <span>·</span>
          <span>{t("settings.historyView.pendingCount", { count: formatLocaleNumber(overview.pendingCount, undefined, locale) })}</span>
          <span>·</span>
          <span>
            {t("settings.historyView.evidenceSummary", {
              samples: formatLocaleNumber(overview.eligibleSampleCount, undefined, locale),
              entries: formatLocaleNumber(overview.eligibleEntryCount, undefined, locale),
            })}
          </span>
        </div>
        {overview.activeProfile && (
          <p className="py-3 text-[13px] text-[var(--color-fg)]">
            {t("settings.historyView.activeProfile", { summary: overview.activeProfile.summaryText })}
          </p>
        )}
        {overview.draftProfile && (
          <div className="flex flex-wrap items-center gap-3 py-3 text-[13px] text-[var(--color-fg)]">
            <span className="min-w-0 flex-1">
              {t("settings.historyView.draftProfile", { summary: overview.draftProfile.summaryText })}
            </span>
            <Button size="sm" variant="primary" onClick={() => void confirmSummary()}>
              {t("settings.historyView.confirmProfile")}
            </Button>
          </div>
        )}
        <Row
          label={t("settings.historyView.stylePreference")}
          message={!overview.summaryAvailable && t("settings.historyView.summaryRequirement")}
        >
          <Button size="sm" disabled={!overview.summaryAvailable || generating} onClick={() => void generateSummary()}>
            {generating ? t("settings.historyView.generating") : t("settings.historyView.generateButton")}
          </Button>
        </Row>
        {rules.map((rule) => (
          <div key={rule.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 py-2.5 text-[13px]">
            <span className="min-w-0 flex-1 basis-40 break-words text-[var(--color-fg)]"><span className="text-[var(--color-fg-subtle)]">{rule.beforeText}</span> → {rule.afterText}</span>
            <span className="text-xs text-[var(--color-fg-subtle)]">
              {rule.scope === "global" ? t("settings.historyView.scopeGlobal") : rule.appName || t("settings.historyView.scopeCurrentApp")}
              {" · "}
              {t("settings.historyView.ruleEvidence", { count: formatLocaleNumber(rule.evidenceCount, undefined, locale) })}
              {" · "}
              {rule.status === "active"
                ? t("settings.historyView.ruleStatusActive")
                : rule.status === "disabled"
                  ? t("settings.historyView.ruleStatusDisabled")
                  : t("settings.historyView.ruleStatusCandidate")}
            </span>
            <div className="flex flex-wrap gap-1.5">
              {rule.hotwordSuggested && <Button size="sm" variant="text" onClick={() => void acceptHotwordSuggestion(rule)}>{t("settings.historyView.addHotword")}</Button>}
              {rule.status === "active" && (
                <Button size="sm" variant="text" onClick={() => void changeRuleScope(rule)}>
                  <Globe2 className="h-3.5 w-3.5" aria-hidden />
                  {rule.scope === "global" ? t("settings.historyView.restrictToApp") : t("settings.historyView.makeGlobal")}
                </Button>
              )}
              {rule.status !== "candidate" && (
                <Button size="sm" variant="text" onClick={() => void toggleRule(rule)}>
                  {rule.status === "disabled" ? t("settings.historyView.enable") : t("settings.historyView.disable")}
                </Button>
              )}
              <Button size="sm" variant="dangerText" onClick={() => void removeRule(rule)}>
                <Trash2 className="h-3.5 w-3.5" aria-hidden />
                {t("settings.historyView.delete")}
              </Button>
            </div>
          </div>
        ))}
      </Group>

      <div className="flex flex-wrap gap-2">
        <label className="relative min-w-0 flex-1 basis-full sm:basis-56">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
          <Input size="sm" className="pl-9" value={search} onChange={(event) => setSearch(event.target.value)} placeholder={t("settings.historyView.searchPlaceholder")} aria-label={t("settings.historyView.searchPlaceholder")} />
        </label>
        <Select size="sm" className="min-w-0 flex-1 basis-32 sm:flex-none sm:basis-40" value={status} onChange={(event) => { setStatus(event.target.value); setOffset(0); }} aria-label={t("settings.historyView.statusFilterLabel")}>
          <option value="">{t("settings.historyView.allStatuses")}</option>
          <option value="recognized">{t("settings.historyView.status.recognized")}</option>
          <option value="processed">{t("settings.historyView.status.processed")}</option>
          <option value="succeeded">{t("settings.historyView.status.succeeded")}</option>
          <option value="failed">{t("settings.historyView.status.failed")}</option>
          <option value="cancelled">{t("settings.historyView.status.cancelled")}</option>
        </Select>
        <Select size="sm" className="min-w-0 flex-1 basis-32 sm:flex-none sm:basis-40" value={taskKind} onChange={(event) => { setTaskKind(event.target.value); setOffset(0); }} aria-label={t("settings.historyView.taskFilterLabel")}>
          <option value="">{t("settings.historyView.allTypes")}</option>
          <option value="dictation">{t("settings.historyView.task.dictation")}</option>
          <option value="translateSpeech">{t("settings.historyView.task.translateSpeech")}</option>
          <option value="editSelection">{t("settings.historyView.task.editSelection")}</option>
          <option value="ask">{t("settings.historyView.task.ask")}</option>
        </Select>
      </div>

      <section aria-busy={!loaded} className="flex flex-col gap-3">
        {page.items.length > 0 && (
          <Group>
            {page.items.map((entry) => (
              <article key={entry.id} className="py-3">
                <div className="mb-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-[var(--color-fg-subtle)]">
                  <span>{taskLabel(entry.taskKind, t)}</span><span>·</span><span>{statusLabel(entry.status, t)}</span>
                  {entry.smartProcessingApplied && <><span>·</span><span>{t("settings.historyView.smartProcessed")}</span></>}
                  {entry.finalTextConfidence && (
                    <>
                      <span>·</span>
                      <span>
                        {t("settings.historyView.finalTextWithSource", {
                          label: finalTextLabel(entry, t),
                          source: finalTextSourceLabel(entry.finalTextSource, t),
                        })}
                      </span>
                    </>
                  )}
                  {entry.correctionKind && <><span>·</span><span>{correctionKindLabel(entry.correctionKind, t)}</span></>}
                  {entry.appName && <><span>·</span><span>{entry.appName}</span></>}
                  <span className="ml-auto">{formatLocaleDateTime(new Date(entry.createdAt * 1000), undefined, locale)}</span>
                </div>
                {editing === entry.id ? (
                  <Textarea value={draft} onChange={(event) => setDraft(event.target.value)} aria-label={t("settings.historyView.editAriaLabel")} autoFocus />
                ) : (
                  <div>
                    <p className="whitespace-pre-wrap break-words text-[13px] leading-6 text-[var(--color-fg)]">{primaryText(entry) || t("settings.historyView.noTranscript")}</p>
                    {entry.finalText && entry.diffSegments.length > 0 && (
                      <div className="mt-2 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg)] p-3 text-[13px] leading-6" aria-label={t("settings.historyView.diffAriaLabel")}>
                        {entry.diffSegments.map((segment, index) => (
                          <span
                            key={`${segment.kind}-${index}`}
                            className={segment.kind === "delete"
                              ? "bg-[var(--color-err)]/15 text-[var(--color-err)] line-through"
                              : segment.kind === "insert"
                                ? "bg-[var(--color-ok)]/15 text-[var(--color-ok)]"
                                : "text-[var(--color-fg-subtle)]"}
                          >{segment.text}</span>
                        ))}
                      </div>
                    )}
                  </div>
                )}
                {entry.error && <p className="mt-2 whitespace-pre-wrap break-words text-xs text-[var(--color-err)]">{entry.error}</p>}
                {entry.finalText && entry.outputText && entry.finalText !== entry.outputText && (
                  <details className="mt-2 text-[13px] text-[var(--color-fg-subtle)]">
                    <summary className="cursor-pointer focus-visible:outline focus-visible:outline-2">{t("settings.historyView.systemOutput")}</summary>
                    <p className="mt-2 whitespace-pre-wrap break-words leading-6">{entry.outputText}</p>
                  </details>
                )}
                {entry.sourceText && entry.sourceText !== primaryText(entry) && (
                  <details className="mt-2 text-[13px] text-[var(--color-fg-subtle)]">
                    <summary className="cursor-pointer focus-visible:outline focus-visible:outline-2">
                      {entry.taskKind === "dictation" ? t("settings.historyView.recognizedOriginal") : t("settings.historyView.originalContent")}
                    </summary>
                    <p className="mt-2 whitespace-pre-wrap break-words leading-6">{entry.sourceText}</p>
                    <Button size="sm" variant="text" className="mt-2" onClick={() => void copy(entry.sourceText)}>{t("settings.historyView.copyOriginal")}</Button>
                  </details>
                )}
                <div className="mt-3 flex flex-wrap gap-1.5">
                  {entry.audioPath && (
                    <Button size="sm" variant={playingId === entry.id ? "primary" : "text"} onClick={() => void toggleAudio(entry)}>
                      {playingId === entry.id ? <Square className="h-3.5 w-3.5" aria-hidden /> : <Volume2 className="h-3.5 w-3.5" aria-hidden />}
                      {playingId === entry.id ? t("settings.historyView.stop") : t("settings.historyView.replay")}
                    </Button>
                  )}
                  <Button size="sm" variant="text" disabled={!primaryText(entry)} onClick={() => void copy(primaryText(entry))}><Clipboard className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.copy")}</Button>
                  {entry.error && <Button size="sm" variant="text" onClick={() => void copy(entry.error!)}>{t("settings.historyView.copyError")}</Button>}
                  <Button size="sm" variant="text" disabled={!entry.outputText || entry.status === "recognized" || entry.status === "processed"} onClick={() => void retry(entry.id)}><RefreshCw className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.retryInject")}</Button>
                  {editing === entry.id ? <>
                    <Button size="sm" variant="primary" onClick={() => void save(entry)}><Check className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.save")}</Button>
                    <Button size="sm" variant="text" onClick={() => setEditing(null)}><X className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.cancel")}</Button>
                  </> : <Button size="sm" variant="text" disabled={!primaryText(entry) || entry.status === "recognized" || entry.status === "processed"} onClick={() => { setEditing(entry.id); setDraft(primaryText(entry)); }}><Pencil className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.edit")}</Button>}
                  {entry.finalTextConfidence === "medium" && <>
                    <Button size="sm" variant="primary" onClick={() => void confirmObserved(entry)}><Check className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.confirmAndLearn")}</Button>
                    <Button size="sm" variant="text" onClick={() => void discardObserved(entry)}><X className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.ignore")}</Button>
                  </>}
                  {entry.finalText && entry.learningStatus === "candidate" && <>
                    <Button size="sm" variant="primary" onClick={() => void confirmLearning(entry)}><Check className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.confirmLearn")}</Button>
                    <Button size="sm" variant="text" onClick={() => void rejectLearning(entry)}><X className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.keepRecordOnly")}</Button>
                  </>}
                  {entry.finalText && entry.learningStatus === "pending" && entry.finalTextConfidence !== "medium" && (
                    <Button size="sm" variant="text" onClick={() => void rejectLearning(entry)}><X className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.excludeLearning")}</Button>
                  )}
                  <Button size="sm" variant="dangerText" onClick={() => void remove(entry.id)}><Trash2 className="h-3.5 w-3.5" aria-hidden />{t("settings.historyView.delete")}</Button>
                </div>
              </article>
            ))}
          </Group>
        )}
        {loaded && page.items.length === 0 && <div className="py-16 text-center text-[13px] text-[var(--color-fg-subtle)]">{t("settings.historyView.noMatches")}</div>}
        <div className="flex items-center justify-between text-xs text-[var(--color-fg-subtle)]">
          <span>{range}</span>
          <div className="flex gap-2">
            <Button size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}>{t("settings.historyView.prevPage")}</Button>
            <Button size="sm" disabled={offset + PAGE_SIZE >= page.total} onClick={() => setOffset(offset + PAGE_SIZE)}>{t("settings.historyView.nextPage")}</Button>
          </div>
        </div>
      </section>
      {dialog}
    </div>
  );
}
