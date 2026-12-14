import { useEffect, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Checkbox } from "@/components/ui/Checkbox";
import { Group, Row } from "@/components/ui/Group";
import { Select, Textarea } from "@/components/ui/Input";
import { Tabs } from "@/components/ui/Tabs";
import { CMD, cmd } from "@/lib/tauri";
import { formatMs, formatRate, modelKey } from "./format";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { useT, type MessageKey } from "@/i18n";
import { benchModelsQuery } from "@/views/developer/ModelBenchPanel";

const STATUS_REFRESH_MS = 500;
const LOCAL_KEY = "local";

interface ModelOption {
  providerId: string;
  providerName: string;
  model: string;
  current: boolean;
}

type LoadStatus =
  | { state: "idle" | "loading" }
  | { state: "ready"; loadMs: number | null }
  | { state: "failed"; error: string };

interface Sample {
  firstTokenMs?: number | null;
  lastTokenMs?: number;
  outputTokens?: number | null;
  tokensEstimated?: boolean;
  tokensPerSec?: number | null;
  error?: string | null;
}

interface CompareRow {
  providerId: string;
  providerName: string;
  modelId: string;
  output?: string;
  sample: Sample;
}

interface CompareResult {
  rawText: string;
  appName: string;
  scene: string;
  rows: CompareRow[];
}

/** 与训练集的场景标签一一对应。 */
const SCENES: [string, MessageKey][] = [
  ["assistant", "developer.localCompare.scene.assistant"],
  ["code", "developer.localCompare.scene.code"],
  ["chat", "developer.localCompare.scene.chat"],
  ["writing", "developer.localCompare.scene.writing"],
  ["search", "developer.localCompare.scene.search"],
  ["general", "developer.localCompare.scene.general"],
];

function sceneLabel(scene: string, t: ReturnType<typeof useT>) {
  const key = SCENES.find(([item]) => item === scene)?.[1];
  return key ? t(key) : scene;
}

function statusText(status: LoadStatus | null, t: ReturnType<typeof useT>) {
  if (status?.state === "failed") return status.error;
  if (status?.state !== "ready") return t("developer.localCompare.statusLoading");
  return status.loadMs === null
    ? t("developer.localCompare.statusReady")
    : t("developer.localCompare.statusReadyWithTime", { duration: formatMs(status.loadMs) });
}

function Metric({ children }: { children: React.ReactNode }) {
  return <td className="px-2 py-2.5 text-right tabular-nums text-[var(--color-fg-muted)]">{children}</td>;
}

function Result({ result }: { result: CompareResult }) {
  const t = useT();
  return (
    <>
      <Group title={t("developer.localCompare.rawTextTitle", { app: result.appName || t("developer.test.sourceText"), scene: sceneLabel(result.scene, t) })}>
        <p className="select-text whitespace-pre-wrap break-words px-3.5 py-3 text-[13px] text-[var(--color-fg-muted)]">{result.rawText}</p>
      </Group>
      <Group title={t("developer.localCompare.speedTitle")}>
        <div className="overflow-x-auto">
          <table className="w-full min-w-[480px] table-fixed text-[13px]">
            <caption className="sr-only">{t("developer.localCompare.speedCaption")}</caption>
            <thead className="text-xs text-[var(--color-fg-subtle)]">
              <tr>
                <th scope="col" className="px-3.5 py-2.5 text-left font-normal">{t("developer.table.model")}</th>
                <th scope="col" className="w-24 px-2 py-2.5 text-right font-normal">{t("developer.table.ttft")}</th>
                <th scope="col" className="w-24 px-2 py-2.5 text-right font-normal">{t("developer.table.tokensPerSec")}</th>
                <th scope="col" className="w-24 px-2 pr-3.5 py-2.5 text-right font-normal">{t("developer.table.totalTime")}</th>
              </tr>
            </thead>
            <tbody>
              {result.rows.map((row) => (
                <tr key={`${row.providerId}/${row.modelId}`} className="border-t border-[var(--color-line)]">
                  <th scope="row" className="min-w-0 px-3.5 py-2.5 text-left font-normal">
                    <div className="[overflow-wrap:anywhere] text-[var(--color-fg)]">{row.modelId}</div>
                    <div className="text-xs text-[var(--color-fg-subtle)]">{row.providerName}</div>
                  </th>
                  <Metric>{formatMs(row.sample.firstTokenMs)}</Metric>
                  <Metric>{formatRate(row.sample.tokensPerSec, row.sample.tokensEstimated)}</Metric>
                  <Metric>{row.sample.error ? "—" : formatMs(row.sample.lastTokenMs)}</Metric>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Group>
      {result.rows.map((row) => (
        <Group key={`${row.providerId}/${row.modelId}`} title={`${row.providerName} · ${row.modelId}`}>
          {row.sample.error ? (
            <p role="alert" className="px-3.5 py-3 text-[13px] [overflow-wrap:anywhere] text-[var(--color-err)]">{row.sample.error}</p>
          ) : (
            <p className="select-text whitespace-pre-wrap break-words px-3.5 py-3 text-[13px] text-[var(--color-fg)]">{row.output}</p>
          )}
        </Group>
      ))}
    </>
  );
}

/** 同一段听写同时交给本地微调模型和选中的云端模型，并排看效果和速度。本地模型打开页面就开始预加载。 */
export function LocalComparePanel() {
  const t = useT();
  const models = useCachedQuery(benchModelsQuery);
  const options: ModelOption[] = models.data ?? [];
  // 默认勾上本地模型和当前在用的模型；列表第一次读到时才设。
  const [picked, setSelected] = useState<string[]>();
  const selected = picked ?? [LOCAL_KEY, ...options.filter((option) => option.current).map(modelKey)];
  const [status, setStatus] = useState<LoadStatus | null>(null);
  const [source, setSource] = useState<"replay" | "text">("replay");
  const [text, setText] = useState("");
  const [scene, setScene] = useState("assistant");
  const [localInput, setLocalInput] = useState<"full" | "trained">("full");
  const [running, setRunning] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<CompareResult | null>(null);

  useEffect(() => {
    void cmd(CMD.devLocalPreload).catch((reason) => setError(String(reason)));
  }, []);

  const loading = !status || status.state === "idle" || status.state === "loading";
  useEffect(() => {
    if (!loading) return;
    const refresh = () => void cmd<LoadStatus>(CMD.devLocalStatus).then(setStatus).catch((reason) => setError(String(reason)));
    refresh();
    const timer = window.setInterval(refresh, STATUS_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [loading]);

  const toggle = (key: string, checked: boolean) => {
    setSelected(checked ? [...selected, key] : selected.filter((item) => item !== key));
  };

  const start = async () => {
    setRunning(true);
    setError("");
    setResult(null);
    const models = options
      .filter((option) => selected.includes(modelKey(option)))
      .map(({ providerId, model }) => ({ providerId, model }));
    const request = {
      models,
      local: selected.includes(LOCAL_KEY),
      localFullPrompt: localInput === "full",
      ...(source === "text" ? { text, scene } : {}),
    };
    try {
      setResult(await cmd<CompareResult>(CMD.devLocalCompare, { request }));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setRunning(false);
      // 对比时本地服务可能被重新加载或启动失败，刷新一次状态。
      void cmd<LoadStatus>(CMD.devLocalStatus).then(setStatus).catch((reason) => setError(String(reason)));
    }
  };

  const cloudCount = selected.filter((key) => key !== LOCAL_KEY).length;

  return (
    <InspectorBody>
      <Group title={t("developer.localCompare.modelsTitle")}>
        <div className="max-h-72 overflow-y-auto [&>*+*]:border-t [&>*+*]:border-[var(--color-line)]">
          <Row
            label={t("developer.localCompare.localModelLabel")}
            controlId="local-compare-local"
            message={<span role={status?.state === "failed" ? "alert" : undefined} className={status?.state === "failed" ? "text-[var(--color-err)]" : undefined}>{statusText(status, t)}</span>}
          >
            <Checkbox id="local-compare-local" checked={selected.includes(LOCAL_KEY)} onChange={(event) => toggle(LOCAL_KEY, event.target.checked)} />
          </Row>
          {options.map((option) => {
            const key = modelKey(option);
            const id = `local-compare-${key}`;
            return (
              <Row key={key} label={`${option.providerName} · ${option.model}${option.current ? t("developer.localCompare.currentSuffix") : ""}`} controlId={id}>
                <Checkbox id={id} checked={selected.includes(key)} onChange={(event) => toggle(key, event.target.checked)} />
              </Row>
            );
          })}
        </div>
      </Group>
      <Group>
        <Row
          label={t("developer.localCompare.localInputLabel")}
          hint={t("developer.localCompare.localInputHint")}
        >
          <Tabs
            variant="view"
            ariaLabel={t("developer.localCompare.localInputLabel")}
            tabs={[{ key: "full", label: t("developer.localCompare.inputFull") }, { key: "trained", label: t("developer.localCompare.inputTrained") }]}
            active={localInput}
            onChange={(key) => setLocalInput(key as "full" | "trained")}
          />
        </Row>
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
          <>
            <Row label={t("developer.localCompare.sceneLabel")}>
              <Select className="w-64" value={scene} aria-label={t("developer.localCompare.sceneLabel")} onChange={(event) => setScene(event.target.value)}>
                {SCENES.map(([key, labelKey]) => <option key={key} value={key}>{t(labelKey)}</option>)}
              </Select>
            </Row>
            <div className="px-3.5 py-3">
              <Textarea aria-label={t("developer.test.textAriaLabel")} rows={4} value={text} onChange={(event) => setText(event.target.value)} />
            </div>
          </>
        )}
        <Row
          label={t("developer.localCompare.runLabel", { count: cloudCount })}
          message={<>{t("developer.localCompare.costNotice")}{(error || models.error) && <span role="alert" className="text-[var(--color-err)]"> {error || t("developer.models.loadFailed", { error: models.error })}</span>}</>}
        >
          <Button
            size="sm"
            variant="primary"
            disabled={running || selected.length === 0 || (source === "text" && !text.trim())}
            onClick={() => void start()}
          >
            {running ? t("developer.localCompare.running") : t("developer.localCompare.start")}
          </Button>
        </Row>
      </Group>
      {result && <Result result={result} />}
    </InspectorBody>
  );
}
