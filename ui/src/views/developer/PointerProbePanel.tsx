import { useEffect, useState } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { Group, ROW_CONTROL_W, Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { useT, type MessageKey } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";

const POLL_MS = 500;

interface ElementInfo {
  controlType: string;
  name: string;
  className: string;
  rect: [number, number, number, number];
}

type PointSource = "text" | "control" | "ocr";

interface Pointing {
  tMs: number;
  x: number;
  y: number;
  result: string | null;
  source: PointSource | null;
  resultMs: number;
  ocrText: string | null;
  ocrMs: number;
  line: { line: string; offset: number; source: ElementInfo } | null;
  lineError?: string;
  element: ElementInfo | null;
  region: { element: ElementInfo; coverage: number } | null;
  trailRect: [number, number, number, number] | null;
  samplesUsed: number;
}

const SOURCE_LABEL_KEYS: Record<PointSource, MessageKey> = {
  text: "developer.pointer.source.text",
  control: "developer.pointer.source.control",
  ocr: "developer.pointer.source.ocr",
};

interface ProbeState {
  status: "idle" | "waiting" | "running" | "done" | "failed";
  seconds?: number;
  error?: string;
  file?: string;
  writeError?: string | null;
  report?: { samples: unknown[]; pointings: Pointing[]; uiaP50Ms: number; uiaMaxMs: number };
}

function describe(element: ElementInfo | null | undefined, t: ReturnType<typeof useT>) {
  if (!element) return t("developer.pointer.unavailable");
  const [left, top, right, bottom] = element.rect;
  const name = element.name.trim() || t("developer.pointer.unnamed");
  const type = element.controlType || element.className || t("developer.pointer.elementFallback");
  return t("developer.pointer.elementFormat", { type, name, width: right - left, height: bottom - top });
}

/** 沿着鼠标轨迹取光标下的控件，和动态上下文现有的截图取词放在一起对比。只读屏幕，不录音。 */
export function PointerProbePanel() {
  const t = useT();
  const [seconds, setSeconds] = useState("15");
  const [state, setState] = useState<ProbeState>({ status: "idle" });
  const [message, setMessage] = useState("");
  const active = state.status === "waiting" || state.status === "running";

  useEffect(() => {
    void cmd<ProbeState>(CMD.devPointerProbeState).then(setState).catch(() => {});
  }, []);

  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      cmd<ProbeState>(CMD.devPointerProbeState).then(setState).catch((reason: unknown) => setMessage(String(reason)));
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [active]);

  const start = () => {
    setMessage("");
    cmd<ProbeState>(CMD.devPointerProbeStart, { seconds: Number(seconds) })
      .then(setState)
      .catch((reason: unknown) => setMessage(String(reason)));
  };
  const stop = () => {
    cmd<ProbeState>(CMD.devPointerProbeCancel).then(setState).catch((reason: unknown) => setMessage(String(reason)));
  };

  const report = state.report;
  const status = state.status === "waiting"
    ? t("developer.pointer.statusWaiting")
    : state.status === "running"
      ? t("developer.pointer.statusRunning")
      : state.status === "failed"
        ? t("developer.pointer.statusFailed", { error: state.error ?? "" })
        : report
          ? t("developer.pointer.statusReport", {
              samples: report.samples.length,
              pointings: report.pointings.length,
              p50: report.uiaP50Ms,
              max: report.uiaMaxMs,
            })
          : "";

  return (
    <InspectorBody>
      <Group>
        <Row label={t("developer.pointer.durationLabel")}>
          <Select className={ROW_CONTROL_W} aria-label={t("developer.pointer.durationLabel")} value={seconds} disabled={active} onChange={(event) => setSeconds(event.target.value)}>
            <option value="10">{t("developer.pointer.durationSeconds", { seconds: 10 })}</option>
            <option value="15">{t("developer.pointer.durationSeconds", { seconds: 15 })}</option>
            <option value="30">{t("developer.pointer.durationSeconds", { seconds: 30 })}</option>
          </Select>
        </Row>
        <Row
          label={t("developer.pointer.testLabel")}
          hint={t("developer.pointer.testHint")}
          message={(status || message) && (
            <span role={state.status === "failed" || message ? "alert" : "status"} className={state.status === "failed" || message ? "text-[var(--color-err)]" : undefined}>
              {message || status}
            </span>
          )}
        >
          {active
            ? <Button size="sm" onClick={stop}>{t("developer.pointer.stop")}</Button>
            : <Button size="sm" variant="primary" onClick={start}>{t("developer.pointer.start")}</Button>}
        </Row>
      </Group>

      {report?.pointings.map((pointing, index) => (
        <Group key={`${pointing.tMs}-${index}`} title={t("developer.pointer.pointingTitle", { index: index + 1, seconds: (pointing.tMs / 1000).toFixed(1) })}>
          <Row label={t("developer.pointer.actualLabel")}>
            <span className="truncate text-right" title={pointing.result ?? ""}>
              {pointing.result
                ? t("developer.pointer.actualFound", {
                    result: pointing.result,
                    source: pointing.source ? t(SOURCE_LABEL_KEYS[pointing.source]) : "",
                    ms: pointing.resultMs,
                  })
                : t("developer.pointer.actualMissing", { ms: pointing.resultMs })}
            </span>
          </Row>
          <Row label={t("developer.pointer.ocrOnlyLabel")}>
            <span className="truncate text-right" title={pointing.ocrText ?? ""}>
              {t("developer.pointer.ocrOnlyValue", { text: pointing.ocrText ?? t("developer.pointer.missing"), ms: pointing.ocrMs })}
            </span>
          </Row>
          <Row label={t("developer.pointer.cursorLineLabel")}>
            <span className="truncate text-right" title={pointing.line?.line ?? pointing.lineError ?? ""}>
              {pointing.line
                ? t("developer.pointer.cursorLineFound", { offset: pointing.line.offset + 1, line: pointing.line.line })
                : t("developer.pointer.cursorLineError", { error: pointing.lineError ?? "" })}
            </span>
          </Row>
          <Row label={t("developer.pointer.cursorControlLabel")}>
            <span className="truncate text-right" title={describe(pointing.element, t)}>{describe(pointing.element, t)}</span>
          </Row>
          <Row label={t("developer.pointer.regionLabel")}>
            <span className="truncate text-right" title={describe(pointing.region?.element, t)}>
              {pointing.region
                ? t("developer.pointer.regionCoverage", { desc: describe(pointing.region.element, t), percent: Math.round(pointing.region.coverage * 100) })
                : t("developer.pointer.unavailable")}
            </span>
          </Row>
        </Group>
      ))}
      {state.file && <p className="text-xs text-[var(--color-fg-subtle)] break-all">{t("developer.pointer.fullLog", { file: state.file })}</p>}
    </InspectorBody>
  );
}
