import { useEffect, useState } from "react";
import { AppWindow, BarChart3, Cpu, Database, FlaskConical, Gauge, History, MousePointer2 } from "lucide-react";
import { InspectorBody, InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, ROW_CONTROL_W, Row } from "@/components/ui/Group";
import { Switch } from "@/components/ui/Switch";
import { Select, Textarea } from "@/components/ui/Input";
import { Tabs } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { CMD, cmd } from "@/lib/tauri";
import { formatMs, formatTime } from "./format";
import { LocalComparePanel } from "./LocalComparePanel";
import { BenchResult, ModelBenchPanel, type BenchRow } from "./ModelBenchPanel";
import { NativeWindowsPanel } from "./NativeWindowsPanel";
import { PointerProbePanel } from "./PointerProbePanel";
import { SmartPreviewPanel } from "./SmartPreviewPanel";
import { setQueryData, useCachedQuery, type Query } from "@/hooks/useCachedQuery";
import { useT, type MessageKey } from "@/i18n";

const RUNS_REFRESH_MS = 3000;
const COLLECT = "collect";
const OVERVIEW = "overview";
const RUNS = "runs";
const TEST = "test";
const BENCH = "bench";
const LOCAL = "local";
const WINDOWS = "windows";
const POINTER = "pointer";

interface RunSummary {
  id: string;
  kind: "dictation" | "assistant" | "smart-test" | "model-bench";
  startedAtMs: number;
  outcome: "succeeded" | "failed" | "cancelled" | "abandoned";
  waitMs?: number;
  totalMs: number;
}

interface Phase {
  name: string;
  ms: number;
  waiting: boolean;
}

interface LlmCall {
  variant?: string;
  scope: string;
  providerName?: string;
  modelId?: string;
  reasoningConfigured?: string;
  temperature?: number | null;
  maxTokens?: number | null;
  durationMs?: number;
  runtimeStartMs?: number | null;
  httpMs?: number | null;
  firstReasoningMs?: number | null;
  firstOutputMs?: number | null;
  userPromptChars?: number;
  outputChars?: number;
  reasoningChars?: number;
  usage?: { inputTokens?: number | null; outputTokens?: number | null; reasoningTokens?: number | null } | null;
  systemPrompt?: string;
  userPrompt?: string;
  output?: string;
  error?: string | null;
}

interface RunRecord extends RunSummary {
  error?: string | null;
  phases?: Phase[];
  promptBreakdown?: Record<string, number> | null;
  connection?: { origin: string; freshMs: number; reusedMs: number; connectionMs: number | null } | null;
  llm?: LlmCall[];
  models?: BenchRow[];
  analysis: { summary: string; hints: string[] };
  timeline?: { tMs: number; event: string; data: unknown }[];
}

interface Distribution {
  name?: string;
  samples: number;
  p50Ms: number;
  p90Ms: number;
  avgPromptChars?: number;
}

interface TraceStats {
  runs: number;
  wait: Distribution;
  phases: Distribution[];
  models: Distribution[];
}

interface TraceStatus {
  tracesDir: string;
  apiUrl: string;
  apiToken?: string;
}

const VARIANT_LABEL_KEYS: Record<string, MessageKey> = {
  baseline: "developer.variant.baseline",
  actual: "developer.variant.actual",
  stream: "developer.variant.stream",
};

const OUTCOME_LABEL_KEYS: Partial<Record<RunSummary["outcome"], MessageKey>> = {
  failed: "developer.outcome.failed",
  cancelled: "developer.outcome.cancelled",
  abandoned: "developer.outcome.abandoned",
};

const PROMPT_SOURCES: [string, MessageKey][] = [
  ["templateChars", "developer.promptSource.template"],
  ["textChars", "developer.promptSource.text"],
  ["activeAppContextChars", "developer.promptSource.activeAppContext"],
  ["globalContextChars", "developer.promptSource.globalContext"],
  ["hotwordsChars", "developer.promptSource.hotwords"],
  ["learningChars", "developer.promptSource.learning"],
  ["promptChars", "developer.promptSource.total"],
];

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

const KIND_LABEL_KEYS: Record<RunSummary["kind"], MessageKey> = {
  dictation: "developer.kind.dictation",
  assistant: "developer.kind.assistant",
  "smart-test": "developer.kind.smartTest",
  "model-bench": "developer.kind.modelBench",
};

function runLabel(run: RunSummary, t: ReturnType<typeof useT>) {
  const duration = formatMs(run.waitMs ?? run.totalMs);
  const outcomeKey = OUTCOME_LABEL_KEYS[run.outcome];
  const outcome = outcomeKey ? t(outcomeKey) : "";
  return `${formatTime(run.startedAtMs)} · ${t(KIND_LABEL_KEYS[run.kind])} · ${outcome || duration}`;
}

function Value({ children }: { children: React.ReactNode }) {
  return <span className="text-[13px] tabular-nums text-[var(--color-fg-muted)]">{children}</span>;
}

function LongText({ label, text }: { label: string; text: string }) {
  const t = useT();
  return (
    <details className="px-3.5 py-3">
      <summary className="cursor-pointer text-[13px] text-[var(--color-fg)]">
        {t("developer.run.charCount", { label, count: text.length })}
      </summary>
      <pre className="mt-2 max-h-72 overflow-auto whitespace-pre-wrap break-words font-mono text-xs text-[var(--color-fg-muted)]">{text}</pre>
    </details>
  );
}

function PhaseRow({ phase, scale }: { phase: Phase; scale: number }) {
  return (
    <Row label={phase.name}>
      <div className={cn(ROW_CONTROL_W, "flex items-center justify-end gap-3")}>
        {phase.waiting && (
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
            <div className="h-full rounded-full bg-[var(--color-fg-subtle)]" style={{ width: `${scale > 0 ? (phase.ms / scale) * 100 : 0}%` }} />
          </div>
        )}
        <span className="w-20 text-right text-xs tabular-nums text-[var(--color-fg-muted)]">{formatMs(phase.ms)}</span>
      </div>
    </Row>
  );
}

function LlmGroup({ call }: { call: LlmCall }) {
  const t = useT();
  const variantKey = call.variant ? VARIANT_LABEL_KEYS[call.variant] : undefined;
  const title = variantKey ? t(variantKey) : call.variant ?? t("developer.llm.title");
  return (
    <Group title={title}>
      <Row label={t("developer.llm.model")}><Value>{call.providerName} / {call.modelId}</Value></Row>
      <Row label={t("developer.llm.reasoning")}><Value>{call.reasoningConfigured || t("developer.common.default")}</Value></Row>
      <Row label={t("developer.llm.tempMaxTokens")}><Value>{call.temperature ?? t("developer.common.default")} · {call.maxTokens ?? t("developer.common.default")}</Value></Row>
      <Row label={t("developer.llm.duration")} message={call.error && <span role="alert" className="text-[var(--color-err)]">{call.error}</span>}>
        <Value>{formatMs(call.durationMs)}</Value>
      </Row>
      {typeof call.runtimeStartMs === "number" && <Row label={t("developer.llm.runtimeStart")}><Value>{formatMs(call.runtimeStartMs)}</Value></Row>}
      {typeof call.httpMs === "number" && <Row label={t("developer.llm.httpAndModel")}><Value>{formatMs(call.httpMs)}</Value></Row>}
      {call.firstReasoningMs !== undefined && <Row label={t("developer.llm.firstReasoning")}><Value>{formatMs(call.firstReasoningMs)}</Value></Row>}
      {call.firstOutputMs !== undefined && <Row label={t("developer.llm.firstOutput")}><Value>{formatMs(call.firstOutputMs)}</Value></Row>}
      <Row label={t("developer.llm.charsBreakdown")}>
        <Value>{call.userPromptChars ?? "—"} / {call.outputChars ?? "—"} / {call.reasoningChars ?? "—"}</Value>
      </Row>
      {call.usage && (
        <Row label={t("developer.llm.tokensBreakdown")}>
          <Value>{call.usage.inputTokens ?? "—"} / {call.usage.outputTokens ?? "—"} / {call.usage.reasoningTokens ?? "—"}</Value>
        </Row>
      )}
      {call.systemPrompt && <LongText label={t("developer.llm.systemPrompt")} text={call.systemPrompt} />}
      {call.userPrompt && <LongText label={t("developer.llm.userPrompt")} text={call.userPrompt} />}
      {call.output && <LongText label={t("developer.llm.output")} text={call.output} />}
    </Group>
  );
}

function RunDetail({ record }: { record: RunRecord }) {
  const t = useT();
  if (record.kind === "model-bench") {
    return (
      <InspectorBody>
        <BenchResult state={{ running: false, models: record.models ?? [] }} analysis={record.analysis} />
      </InspectorBody>
    );
  }
  const phases = record.phases ?? [];
  const scale = Math.max(0, ...phases.filter((phase) => phase.waiting).map((phase) => phase.ms));
  const breakdown = record.promptBreakdown;
  return (
    <InspectorBody>
      <Group title={t("developer.run.summary")}>
        <p className="px-3.5 py-3 text-[13px] text-[var(--color-fg)]">{record.analysis.summary}</p>
        {record.error && <p role="alert" className="px-3.5 py-3 text-[13px] text-[var(--color-err)]">{record.error}</p>}
        {record.analysis.hints.map((hint) => (
          <p key={hint} className="px-3.5 py-3 text-[13px] text-[var(--color-fg-muted)]">{hint}</p>
        ))}
      </Group>
      {phases.length > 0 && (
        <Group title={t("developer.run.timing")}>
          {phases.map((phase) => <PhaseRow key={phase.name} phase={phase} scale={scale} />)}
        </Group>
      )}
      {record.connection && (
        <Group title={t("developer.run.connectionTitle", { origin: record.connection.origin })}>
          <Row label={t("developer.run.freshConnection")}><Value>{formatMs(record.connection.freshMs)}</Value></Row>
          <Row label={t("developer.run.reusedConnection")}><Value>{formatMs(record.connection.reusedMs)}</Value></Row>
          <Row label={t("developer.run.connectionOverhead")}><Value>{record.connection.connectionMs === null ? t("developer.run.unmeasured") : formatMs(record.connection.connectionMs)}</Value></Row>
        </Group>
      )}
      {(record.llm ?? []).map((call, index) => <LlmGroup key={index} call={call} />)}
      {breakdown && (
        <Group title={t("developer.run.promptBreakdown")}>
          {PROMPT_SOURCES.map(([key, labelKey]) => <Row key={key} label={t(labelKey)}><Value>{breakdown[key] ?? 0}</Value></Row>)}
        </Group>
      )}
      {(record.timeline ?? []).length > 0 && (
        <Group title={t("developer.run.timeline")}>
          {record.timeline?.map((entry, index) => (
            <details key={index} className="px-3.5 py-2">
              <summary className="cursor-pointer font-mono text-xs text-[var(--color-fg-muted)]">
                {formatMs(entry.tMs)} · {entry.event}
              </summary>
              <pre className="mt-2 max-h-72 overflow-auto whitespace-pre-wrap break-words font-mono text-xs text-[var(--color-fg-subtle)]">
                {JSON.stringify(entry.data, null, 2)}
              </pre>
            </details>
          ))}
        </Group>
      )}
    </InspectorBody>
  );
}

interface CollectSwitch {
  enabled: boolean;
}

/** 每次听写保存原始麦克风声音和送去识别的声音，用真实录音排查识别问题。 */
export const audioRecordingQuery: Query<CollectSwitch & { dir: string }> = {
  key: "devAudioRecording",
  load: () => cmd(CMD.devAudioRecording),
};

/** 每次语音输入成功后保存一条训练样本，供以后微调本地整理模型。 */
export const trainingSamplesQuery: Query<CollectSwitch & { path: string }> = {
  key: "devTrainingSamples",
  load: () => cmd(CMD.devTrainingSamples),
};

function CollectSwitchRow<T extends CollectSwitch>({ query, command, label, hint }: {
  query: Query<T>;
  command: string;
  label: string;
  hint: (state: T | undefined) => string;
}) {
  const current = useCachedQuery(query);
  const state = current.data;
  const [saveError, setError] = useState("");
  const error = saveError || current.error;

  const toggle = (enabled: boolean) => {
    setError("");
    void cmd<T>(command, { enabled })
      .then((next) => setQueryData(query, next))
      .catch((reason) => setError(String(reason)));
  };

  return (
    <Row
      label={label}
      hint={hint(state)}
      message={error && <span role="alert" className="text-[var(--color-err)]">{error}</span>}
    >
      <Switch label={label} checked={state?.enabled ?? false} disabled={!state} onChange={toggle} />
    </Row>
  );
}

function CollectPanel() {
  const t = useT();
  const statusQuery = useCachedQuery(traceStatusQuery);
  const status = statusQuery.data;
  return (
    <InspectorBody>
      {statusQuery.error && <p role="alert" className="text-xs text-[var(--color-err)]">{statusQuery.error}</p>}
      <Group>
        <CollectSwitchRow
          query={trainingSamplesQuery}
          command={CMD.devTrainingSamples}
          label={t("developer.collect.trainingSamples.label")}
          hint={(state) => t("developer.collect.trainingSamples.hint", { path: state?.path ?? t("developer.collect.trainingSamples.defaultPath") })}
        />
        <CollectSwitchRow
          query={audioRecordingQuery}
          command={CMD.devAudioRecording}
          label={t("developer.collect.audioRecording.label")}
          hint={(state) => t("developer.collect.audioRecording.hint", { dir: state?.dir ?? t("developer.collect.audioRecording.defaultDir") })}
        />
      </Group>
      {status && (
        <Group title={t("developer.collect.locationsTitle")}>
          <Row label={t("developer.collect.tracesDir")}><span className="select-text font-mono text-xs text-[var(--color-fg-muted)]">{status.tracesDir}</span></Row>
          <Row label={t("developer.collect.apiUrl")}><span className="select-text font-mono text-xs text-[var(--color-fg-muted)]">{status.apiUrl}</span></Row>
          {status.apiToken && (
            <Row label={t("developer.collect.apiToken")}><span className="select-text font-mono text-xs text-[var(--color-fg-muted)]">{status.apiToken}</span></Row>
          )}
        </Group>
      )}
    </InspectorBody>
  );
}

export const traceStatsQuery: Query<TraceStats> = { key: "devTraceStats", load: () => cmd<TraceStats>(CMD.devTraceStats) };
export const traceStatusQuery: Query<TraceStatus> = { key: "devTraceStatus", load: () => cmd<TraceStatus>(CMD.devTraceStatus) };

function OverviewPanel() {
  const t = useT();
  const statsQuery = useCachedQuery(traceStatsQuery);
  const stats = statsQuery.data;

  return (
    <InspectorBody>
      {statsQuery.error && <p role="alert" className="text-xs text-[var(--color-err)]">{statsQuery.error}</p>}
      {stats && (
        <>
          <Group title={t("developer.overview.recentRuns", { count: stats.runs })}>
            <Row label={t("developer.overview.waitLabel")}><Value>{formatMs(stats.wait.p50Ms)} / {formatMs(stats.wait.p90Ms)}</Value></Row>
            {stats.phases.map((phase) => (
              <Row key={phase.name} label={phase.name}><Value>{formatMs(phase.p50Ms)} / {formatMs(phase.p90Ms)}</Value></Row>
            ))}
          </Group>
          {stats.models.length > 0 && (
            <Group title={t("developer.overview.modelsTitle")}>
              {stats.models.map((model) => (
                <Row key={model.name} label={model.name} hint={t("developer.overview.modelHint", { samples: model.samples, avgPromptChars: model.avgPromptChars ?? 0 })}>
                  <Value>{formatMs(model.p50Ms)} / {formatMs(model.p90Ms)}</Value>
                </Row>
              ))}
            </Group>
          )}
        </>
      )}
    </InspectorBody>
  );
}

function SmartTestPanel({ onFinished }: { onFinished: () => void }) {
  const t = useT();
  const [source, setSource] = useState<"replay" | "text">("replay");
  const [text, setText] = useState("");
  const [running, setRunning] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<RunRecord | null>(null);

  const start = async () => {
    setRunning(true);
    setError("");
    setResult(null);
    try {
      const request = source === "text" ? { text } : { fromRun: "latest" };
      setResult(await cmd<RunRecord>(CMD.devTraceSmartTest, { request }));
      onFinished();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setRunning(false);
    }
  };

  return (
    <InspectorBody>
      <SmartPreviewPanel />
      <Group>
        <Row label={t("developer.test.sourceLabel")}>
          <Tabs
            variant="view"
            ariaLabel={t("developer.test.sourceLabel")}
            tabs={[{ key: "replay", label: t("developer.test.sourceReplay") }, { key: "text", label: t("developer.test.sourceText") }]}
            active={source}
            onChange={(key) => setSource(key as "replay" | "text")}
          />
        </Row>
        {source === "text" && (
          <div className="px-3.5 py-3">
            <Textarea aria-label={t("developer.test.textAriaLabel")} rows={4} value={text} onChange={(event) => setText(event.target.value)} />
          </div>
        )}
        <Row
          label={t("developer.test.runLabel")}
          message={<>{t("developer.test.costNotice")}{error && <span role="alert" className="text-[var(--color-err)]"> {error}</span>}</>}
        >
          <Button size="sm" variant="primary" disabled={running || (source === "text" && !text.trim())} onClick={() => void start()}>
            {running ? t("developer.test.running") : t("developer.test.start")}
          </Button>
        </Row>
      </Group>
      {result && <RunDetail record={result} />}
    </InspectorBody>
  );
}

export const traceRunsQuery: Query<RunSummary[]> = { key: "devTraceRuns", load: () => cmd<RunSummary[]>(CMD.devTraceRuns) };

/** 一次运行的完整记录；记录写完就不再变，切回来直接用上次读到的。 */
function traceRunQuery(id: string): Query<RunRecord | null> {
  return { key: `devTraceRun:${id}`, load: async () => (id ? cmd<RunRecord | null>(CMD.devTraceRun, { id }) : null) };
}

/** 开发者模式：采集训练数据、查看每次听写的耗时记录，并测试智能处理和模型速度。 */
export function DeveloperPage() {
  const t = useT();
  const runsQuery = useCachedQuery(traceRunsQuery);
  const runs = runsQuery.data ?? [];
  const [active, setActive] = useState<string>(COLLECT);
  // 没选过时跟着最新一次走；选过就停在那一次，新记录进来也不跳。
  const [pickedRun, setPickedRun] = useState("");
  const runId = active === RUNS ? pickedRun || runs[0]?.id || "" : "";
  const recordQuery = useCachedQuery(traceRunQuery(runId));
  const record = runId ? recordQuery.data ?? null : null;
  const error = runsQuery.error || (runId ? recordQuery.error : "");
  const refresh = runsQuery.refresh;

  useEffect(() => {
    const timer = window.setInterval(() => void refresh(), RUNS_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [refresh]);

  const items: NodeItem<string>[] = [
    { key: COLLECT, label: t("developer.nav.collect"), icon: <Database {...iconProps} /> },
    { key: OVERVIEW, label: t("developer.nav.overview"), icon: <BarChart3 {...iconProps} /> },
    { key: RUNS, label: t("developer.nav.runs"), icon: <History {...iconProps} /> },
    { key: TEST, label: t("developer.nav.smartTest"), icon: <FlaskConical {...iconProps} />, dividerBefore: true },
    { key: BENCH, label: t("developer.nav.modelBench"), icon: <Gauge {...iconProps} /> },
    { key: WINDOWS, label: t("developer.nav.nativeWindows"), icon: <AppWindow {...iconProps} /> },
    ...(isMacOS ? [] : [{ key: POINTER, label: t("developer.nav.pointerProbe"), icon: <MousePointer2 {...iconProps} /> }]),
    // 本地模型对比依赖仓库 `.local-data/` 里的模型和 llama.cpp，只有开发构建有。
    ...(import.meta.env.DEV ? [{ key: LOCAL, label: t("developer.nav.localCompare"), icon: <Cpu {...iconProps} /> }] : []),
  ];
  const activeItem = items.find((item) => item.key === active);
  const runPicker = active === RUNS && runs.length > 0 && (
    <Select aria-label={t("developer.runs.pickerAriaLabel")} className="w-80" size="sm" value={runId} onChange={(event) => setPickedRun(event.target.value)}>
      {runs.map((run) => <option key={run.id} value={run.id}>{runLabel(run, t)}</option>)}
    </Select>
  );

  return (
    <MasterDetail
      wide
      title={t("developer.title")}
      activeKey={active}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("developer.nav.ariaLabel")} items={items} active={active} onSelect={setActive} />}
    >
      <InspectorHeader title={activeItem?.label ?? ""} right={runPicker} />
      {error && <p role="alert" className="-mt-2 mb-4 text-xs text-[var(--color-err)]">{error}</p>}
      {active === COLLECT && <CollectPanel />}
      {active === OVERVIEW && <OverviewPanel />}
      {active === RUNS && runsQuery.data && runs.length === 0 && (
        <p className="text-[13px] text-[var(--color-fg-muted)]">{t("developer.runs.empty")}</p>
      )}
      {active === TEST && <SmartTestPanel onFinished={refresh} />}
      {active === BENCH && <ModelBenchPanel onFinished={refresh} />}
      {active === LOCAL && <LocalComparePanel />}
      {active === WINDOWS && <NativeWindowsPanel />}
      {active === POINTER && <PointerProbePanel />}
      {record && <RunDetail record={record} />}
    </MasterDetail>
  );
}
