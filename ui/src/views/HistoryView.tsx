import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Brain, Check, Clipboard, Globe2, Pencil, RefreshCw, Search, Square, Trash2, Volume2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input, Select, Textarea } from "@/components/ui/Input";
import { PageHeader } from "@/components/ui/PageHeader";
import { UsageSummaryLine } from "@/views/history/UsageSummaryLine";
import { Group, Row } from "@/components/ui/Group";
import { useConfirm } from "@/components/ui/useConfirm";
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

function taskLabel(kind: HistoryEntry["taskKind"]) {
  return ({ dictation: "语音输入", translateSpeech: "翻译输入", editSelection: "选区编辑", ask: "智能助手" } as const)[kind] || kind;
}

function statusLabel(status: HistoryEntry["status"]) {
  return ({ recognized: "原文已保存", processed: "结果已保存，待输入", succeeded: "已完成", failed: "失败", cancelled: "已取消" } as const)[status] || status;
}

function finalTextLabel(entry: HistoryEntry) {
  if (entry.learningStatus === "active") return "已学习";
  if (entry.learningStatus === "candidate") return "候选规则";
  if (entry.learningStatus === "pending") return entry.finalTextConfidence === "medium" ? "待确认" : "已捕获";
  if (entry.learningStatus === "rejected") return "不参与学习";
  if (entry.finalTextConfidence === "confirmed") return "已确认";
  if (entry.finalTextConfidence === "high") return "已捕获";
  if (entry.finalTextConfidence === "medium") return "待确认";
  return "";
}

function finalTextSourceLabel(source: HistoryEntry["finalTextSource"]) {
  return ({ keyboard: "回车发送", click: "点击发送", autoEnter: "自动回车", manual: "手工确认" } as const)[source || "keyboard"];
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
    if (!page.total) return "暂无记录";
    return `${offset + 1}–${Math.min(offset + PAGE_SIZE, page.total)} / ${page.total}`;
  }, [loaded, offset, page.total]);

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      notify("已复制");
    } catch (error) {
      notify(`复制失败：${String(error)}`, "err");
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
        title: "确认删除学习规则",
        message: `确定删除学习规则“${rule.beforeText} → ${rule.afterText}”吗？`,
        confirmLabel: "删除",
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
      notify("该词已经在热词表中");
      return;
    }
    if (hotwords.length >= MAX_HOTWORDS) {
      notify("热词数量已达到上限");
      return;
    }
    try {
      await patchCustomization({ hotwords: [...hotwords, { text, weight: DEFAULT_HOTWORD_WEIGHT }] });
      notify(`已将“${text}”加入热词表`);
    } catch (error) {
      notifyError(error);
    }
  }

  async function generateSummary() {
    if (
      !(await confirm({
        title: "生成表达偏好草稿",
        message:
          "将向当前默认大语言模型发送最多 30 条脱敏的局部修改样本，用于生成表达偏好草稿。是否继续？",
        confirmLabel: "发送并生成",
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
        notify("播放历史录音失败", "err");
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
        title: "确认删除历史记录",
        message: "确定删除这条本地历史吗？删除后不可恢复。",
        confirmLabel: "删除",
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
      notify("已重新注入");
    } catch (error) {
      notifyError(error);
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <PageHeader
        title="历史"
        description="默认保留最近 30 天的本地语音输入与智能助手结果；在历史设置中开启「保存历史录音」后可回放诊断收音。"
        actions={<Button size="sm" onClick={openLearningSettings}>历史设置</Button>}
      />
      <UsageSummaryLine />
      {page.recoveryNotice && (
        <p role="alert" className="rounded-[var(--radius-md)] border border-[var(--color-warn)]/40 bg-[var(--color-warn)]/10 px-3.5 py-3 text-[13px] text-[var(--color-fg)]">
          {page.recoveryNotice}
        </p>
      )}
      <Group title="个性化学习">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 py-3 text-xs text-[var(--color-fg-subtle)]">
          <Brain className="h-3.5 w-3.5" aria-hidden />
          <span>{overview.activeRuleCount} 条生效规则</span>
          <span>·</span>
          <span>{overview.pendingCount} 条待处理</span>
          <span>·</span>
          <span>{overview.eligibleSampleCount} 条有效证据 / {overview.eligibleEntryCount} 次语音输入</span>
        </div>
        {overview.activeProfile && <p className="py-3 text-[13px] text-[var(--color-fg)]">当前表达偏好：{overview.activeProfile.summaryText}</p>}
        {overview.draftProfile && (
          <div className="flex flex-wrap items-center gap-3 py-3 text-[13px] text-[var(--color-fg)]">
            <span className="min-w-0 flex-1">待确认偏好：{overview.draftProfile.summaryText}</span>
            <Button size="sm" variant="primary" onClick={() => void confirmSummary()}>确认生效</Button>
          </div>
        )}
        <Row
          label="表达偏好"
          message={!overview.summaryAvailable && "需要至少 10 条有效证据，来自 5 次不同语音输入"}
        >
          <Button size="sm" disabled={!overview.summaryAvailable || generating} onClick={() => void generateSummary()}>{generating ? "正在生成…" : "生成表达偏好"}</Button>
        </Row>
        {rules.map((rule) => (
          <div key={rule.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 py-2.5 text-[13px]">
            <span className="min-w-0 flex-1 basis-40 break-words text-[var(--color-fg)]"><span className="text-[var(--color-fg-subtle)]">{rule.beforeText}</span> → {rule.afterText}</span>
            <span className="text-xs text-[var(--color-fg-subtle)]">{rule.scope === "global" ? "全局" : rule.appName || "当前应用"} · {rule.evidenceCount} 次证据 · {rule.status === "active" ? "生效中" : rule.status === "disabled" ? "已停用" : "候选"}</span>
            <div className="flex flex-wrap gap-1.5">
              {rule.hotwordSuggested && <Button size="sm" variant="text" onClick={() => void acceptHotwordSuggestion(rule)}>加入热词</Button>}
              {rule.status === "active" && <Button size="sm" variant="text" onClick={() => void changeRuleScope(rule)}><Globe2 className="h-3.5 w-3.5" aria-hidden />{rule.scope === "global" ? "限制应用" : "设为全局"}</Button>}
              {rule.status !== "candidate" && <Button size="sm" variant="text" onClick={() => void toggleRule(rule)}>{rule.status === "disabled" ? "启用" : "停用"}</Button>}
              <Button size="sm" variant="dangerText" onClick={() => void removeRule(rule)}><Trash2 className="h-3.5 w-3.5" aria-hidden />删除</Button>
            </div>
          </div>
        ))}
      </Group>

      <div className="flex flex-wrap gap-2">
        <label className="relative min-w-0 flex-1 basis-full sm:basis-56">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-[var(--color-fg-faint)]" aria-hidden />
          <Input size="sm" className="pl-9" value={search} onChange={(event) => setSearch(event.target.value)} placeholder="搜索历史" aria-label="搜索历史" />
        </label>
        <Select size="sm" className="min-w-0 flex-1 basis-32 sm:flex-none sm:basis-40" value={status} onChange={(event) => { setStatus(event.target.value); setOffset(0); }} aria-label="结果状态">
          <option value="">全部状态</option><option value="recognized">原文已保存</option><option value="processed">结果已保存，待输入</option><option value="succeeded">已完成</option><option value="failed">失败</option><option value="cancelled">已取消</option>
        </Select>
        <Select size="sm" className="min-w-0 flex-1 basis-32 sm:flex-none sm:basis-40" value={taskKind} onChange={(event) => { setTaskKind(event.target.value); setOffset(0); }} aria-label="任务类型">
          <option value="">全部类型</option><option value="dictation">语音输入</option><option value="translateSpeech">翻译输入</option><option value="editSelection">选区编辑</option><option value="ask">智能助手</option>
        </Select>
      </div>

      <section aria-busy={!loaded} className="flex flex-col gap-3">
        {page.items.length > 0 && (
          <Group>
            {page.items.map((entry) => (
              <article key={entry.id} className="py-3">
                <div className="mb-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-[var(--color-fg-subtle)]">
                  <span>{taskLabel(entry.taskKind)}</span><span>·</span><span>{statusLabel(entry.status)}</span>
                  {entry.smartProcessingApplied && <><span>·</span><span>经过智能处理</span></>}
                  {entry.finalTextConfidence && <><span>·</span><span>{finalTextLabel(entry)}（{finalTextSourceLabel(entry.finalTextSource)}）</span></>}
                  {entry.correctionKind && <><span>·</span><span>{({ lexical: "词语纠错", punctuation: "标点", format: "格式", style: "表达调整", rewrite: "大幅改写", sensitive: "敏感内容", unknown: "未分类" } as const)[entry.correctionKind]}</span></>}
                  {entry.appName && <><span>·</span><span>{entry.appName}</span></>}
                  <span className="ml-auto">{new Date(entry.createdAt * 1000).toLocaleString()}</span>
                </div>
                {editing === entry.id ? (
                  <Textarea value={draft} onChange={(event) => setDraft(event.target.value)} aria-label="修正结果" autoFocus />
                ) : (
                  <div>
                    <p className="whitespace-pre-wrap break-words text-[13px] leading-6 text-[var(--color-fg)]">{primaryText(entry) || "未获得识别文字"}</p>
                    {entry.finalText && entry.diffSegments.length > 0 && (
                      <div className="mt-2 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg)] p-3 text-[13px] leading-6" aria-label="最终草稿差异">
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
                    <summary className="cursor-pointer focus-visible:outline focus-visible:outline-2">系统输出</summary>
                    <p className="mt-2 whitespace-pre-wrap break-words leading-6">{entry.outputText}</p>
                  </details>
                )}
                {entry.sourceText && entry.sourceText !== primaryText(entry) && (
                  <details className="mt-2 text-[13px] text-[var(--color-fg-subtle)]">
                    <summary className="cursor-pointer focus-visible:outline focus-visible:outline-2">{entry.taskKind === "dictation" ? "识别原文" : "原始内容"}</summary>
                    <p className="mt-2 whitespace-pre-wrap break-words leading-6">{entry.sourceText}</p>
                    <Button size="sm" variant="text" className="mt-2" onClick={() => void copy(entry.sourceText)}>复制原文</Button>
                  </details>
                )}
                <div className="mt-3 flex flex-wrap gap-1.5">
                  {entry.audioPath && (
                    <Button size="sm" variant={playingId === entry.id ? "primary" : "text"} onClick={() => void toggleAudio(entry)}>
                      {playingId === entry.id ? <Square className="h-3.5 w-3.5" aria-hidden /> : <Volume2 className="h-3.5 w-3.5" aria-hidden />}
                      {playingId === entry.id ? "停止" : "回放"}
                    </Button>
                  )}
                  <Button size="sm" variant="text" disabled={!primaryText(entry)} onClick={() => void copy(primaryText(entry))}><Clipboard className="h-3.5 w-3.5" aria-hidden />复制</Button>
                  {entry.error && <Button size="sm" variant="text" onClick={() => void copy(entry.error!)}>复制错误</Button>}
                  <Button size="sm" variant="text" disabled={!entry.outputText || entry.status === "recognized" || entry.status === "processed"} onClick={() => void retry(entry.id)}><RefreshCw className="h-3.5 w-3.5" aria-hidden />重试注入</Button>
                  {editing === entry.id ? <>
                    <Button size="sm" variant="primary" onClick={() => void save(entry)}><Check className="h-3.5 w-3.5" aria-hidden />保存</Button>
                    <Button size="sm" variant="text" onClick={() => setEditing(null)}><X className="h-3.5 w-3.5" aria-hidden />取消</Button>
                  </> : <Button size="sm" variant="text" disabled={!primaryText(entry) || entry.status === "recognized" || entry.status === "processed"} onClick={() => { setEditing(entry.id); setDraft(primaryText(entry)); }}><Pencil className="h-3.5 w-3.5" aria-hidden />修正</Button>}
                  {entry.finalTextConfidence === "medium" && <>
                    <Button size="sm" variant="primary" onClick={() => void confirmObserved(entry)}><Check className="h-3.5 w-3.5" aria-hidden />确认并学习</Button>
                    <Button size="sm" variant="text" onClick={() => void discardObserved(entry)}><X className="h-3.5 w-3.5" aria-hidden />忽略</Button>
                  </>}
                  {entry.finalText && entry.learningStatus === "candidate" && <>
                    <Button size="sm" variant="primary" onClick={() => void confirmLearning(entry)}><Check className="h-3.5 w-3.5" aria-hidden />确认学习</Button>
                    <Button size="sm" variant="text" onClick={() => void rejectLearning(entry)}><X className="h-3.5 w-3.5" aria-hidden />仅保留记录</Button>
                  </>}
                  {entry.finalText && entry.learningStatus === "pending" && entry.finalTextConfidence !== "medium" && (
                    <Button size="sm" variant="text" onClick={() => void rejectLearning(entry)}><X className="h-3.5 w-3.5" aria-hidden />不参与学习</Button>
                  )}
                  <Button size="sm" variant="dangerText" onClick={() => void remove(entry.id)}><Trash2 className="h-3.5 w-3.5" aria-hidden />删除</Button>
                </div>
              </article>
            ))}
          </Group>
        )}
        {loaded && page.items.length === 0 && <div className="py-16 text-center text-[13px] text-[var(--color-fg-subtle)]">没有符合条件的记录</div>}
        <div className="flex items-center justify-between text-xs text-[var(--color-fg-subtle)]">
          <span>{range}</span><div className="flex gap-2"><Button size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}>上一页</Button><Button size="sm" disabled={offset + PAGE_SIZE >= page.total} onClick={() => setOffset(offset + PAGE_SIZE)}>下一页</Button></div>
        </div>
      </section>
      {dialog}
    </div>
  );
}
