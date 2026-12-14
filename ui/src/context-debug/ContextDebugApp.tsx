import { useEffect, useState } from "react";
import { Crosshair, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Select } from "@/components/ui/Input";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd, type AppSnapshot } from "@/lib/tauri";
import { cn } from "@/lib/cn";
import {
  loadModelCatalog,
  ocrOptionsForScene,
  type OcrModelOption,
} from "@/features/asr/modelRegistry";
import {
  contextDebugShortcutLabel,
  defaultOcrModelId,
  defaultOcrOption,
  isMacOS,
} from "@/lib/platform";
import { useEntryTheme } from "@/hooks/useEntryTheme";
import { useEntryLocale } from "@/hooks/useEntryLocale";
import { tFor, useT, type Locale, type MessageKey } from "@/i18n";

const resolveContextDebugWindowTitle = (locale: Locale) => tFor(locale, "assistant.contextDebugWindowTitle");

const MAX_CAPTURE_SIDE_OPTIONS = [1600, 2200, 2800, 3400, 4000] as const;

type CaptureStatus =
  | "captured"
  | "empty"
  | "blocked"
  | "sensitive"
  | "timedOut"
  | "unsupported"
  | "failed";

interface DebugResult {
  status: CaptureStatus;
  captureMethod: "nativeText" | "ocr";
  source?: "accessibility" | "ia2Text" | "uiaTextPattern" | "win32Message" | "officeNative" | "msaa" | "clipboardDeep" | "ocr" | null;
  appName: string;
  processName: string;
  processId: number;
  windowTitle?: string | null;
  selectedText?: string | null;
  focusedText?: string | null;
  caretContext?: string | null;
  visibleText: string[];
  documentText: string[];
  ocrText: string[];
  ocrBlocks: OcrTextBlock[];
  screenshotWidth: number;
  screenshotHeight: number;
  screenshotElapsedMs: number;
  modelInitMs: number;
  ocrElapsedMs: number;
  screenshotDataUrl?: string | null;
  diagnostics: string[];
  elapsedMs: number;
  truncated: boolean;
  formattedContext: string;
  message?: string | null;
  ocrModel?: string | null;
  maxCaptureSide?: number | null;
}

interface NormalizedRegion {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

interface OcrTextBlock {
  text: string;
  confidence: number;
  bounds: NormalizedRegion;
}

const STATUS: Record<CaptureStatus, { labelKey: MessageKey; tone: string }> = {
  captured: { labelKey: "assistant.contextDebug.status.captured", tone: "text-[var(--color-ok)]" },
  empty: { labelKey: "assistant.contextDebug.status.empty", tone: "text-[var(--color-warn)]" },
  blocked: { labelKey: "assistant.contextDebug.status.blocked", tone: "text-[var(--color-warn)]" },
  sensitive: { labelKey: "assistant.contextDebug.status.sensitive", tone: "text-[var(--color-warn)]" },
  timedOut: { labelKey: "assistant.contextDebug.status.timedOut", tone: "text-[var(--color-err)]" },
  unsupported: { labelKey: "assistant.contextDebug.status.unsupported", tone: "text-[var(--color-err)]" },
  failed: { labelKey: "assistant.contextDebug.status.failed", tone: "text-[var(--color-err)]" },
};

function ResultSection({ title, value }: { title: string; value?: string | null }) {
  const t = useT();
  return (
    <section className="rounded-[var(--radius-lg)] border border-[var(--color-line)] bg-[var(--color-surface)] p-4">
      <h2 className="text-xs font-medium text-[var(--color-fg-muted)]">{title}</h2>
      <pre className="mt-2 max-h-52 overflow-auto whitespace-pre-wrap break-words font-mono text-xs leading-5 text-[var(--color-fg)]">
        {value || t("assistant.contextDebug.emptyValue")}
      </pre>
    </section>
  );
}

export function ContextDebugApp() {
  useEntryTheme();
  useEntryLocale(resolveContextDebugWindowTitle);
  const t = useT();
  const [result, setResult] = useState<DebugResult>();
  const [capturing, setCapturing] = useState(false);
  const [ocrModel, setOcrModel] = useState(defaultOcrModelId);
  const [maxCaptureSide, setMaxCaptureSide] = useState<number>(MAX_CAPTURE_SIDE_OPTIONS[0]);
  const [ocrModels, setOcrModels] = useState<OcrModelOption[]>([
    defaultOcrOption,
  ]);

  useEffect(() => {
    void Promise.all([
      loadModelCatalog(),
      cmd<AppSnapshot>(CMD.getAppSnapshot),
    ])
      .then(([, snapshot]) => {
        const models = ocrOptionsForScene("activeAppContext");
        const dictation = snapshot.settings.dictationPrefs;
        const storedModel = typeof dictation.activeAppContextOcrModel === "string"
          ? dictation.activeAppContextOcrModel
          : "";
        const legacyPpOcr = dictation.activeAppContextOcrEngine === "ppocr";
        const selected = models.some((model) => model.value === storedModel)
          ? storedModel
          : legacyPpOcr
            ? models.find((model) => model.value === "local-ppocr-v6-tiny")?.value || defaultOcrModelId
            : defaultOcrModelId;
        setOcrModels(models);
        setOcrModel(selected);
      })
      .catch(() => setOcrModels([
        defaultOcrOption,
      ]));
  }, []);

  useTauriEvent<{ state?: "waiting" | "capturing" }>(EVT.contextDebugState, (payload) => {
    setCapturing(payload.state === "capturing");
    if (payload.state === "waiting") setResult(undefined);
  });
  useTauriEvent<DebugResult>(EVT.contextDebugResult, (payload) => {
    setResult(payload);
    setCapturing(false);
  });

  // 调试参数只影响本窗口触发的捕获，不写入应用设置；每次变更都同步给后端，下一次捕获立即生效。
  useEffect(() => {
    void cmd(CMD.setActiveAppContextDebugOverrides, { ocrModel, maxCaptureSide });
  }, [ocrModel, maxCaptureSide]);

  const close = async () => {
    await cmd(CMD.closeActiveAppContextDebug);
  };

  const status = result ? STATUS[result.status] : undefined;
  return (
    <div className="flex h-screen flex-col overflow-hidden border border-[var(--color-line-strong)] bg-[var(--color-bg)]">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center justify-between border-b border-[var(--color-line)] bg-[var(--color-bg-titlebar)] px-3"
      >
        <div data-tauri-drag-region className="flex items-center gap-2 text-sm font-medium">
          <Crosshair className="h-4 w-4 text-[var(--color-accent-text)]" strokeWidth={1.8} aria-hidden />
          {t("assistant.contextDebugWindowTitle")}
        </div>
        <IconButton label={t("assistant.contextDebug.closeAria")} className="no-drag" onClick={() => void close()}>
          <X className="h-4 w-4" strokeWidth={1.8} aria-hidden />
        </IconButton>
      </header>

      <main className="min-h-0 flex-1 overflow-y-auto p-5">
        <section className="rounded-[var(--radius-lg)] border border-[var(--accent-ring)] bg-[var(--accent-soft)] p-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <p className="text-sm font-medium text-[var(--color-fg)]">
                {capturing ? t("assistant.contextDebug.readingWindow") : t("assistant.contextDebug.pressShortcutPrompt")}
              </p>
              <p className="mt-1 text-xs leading-5 text-[var(--color-fg-subtle)]">
                {t("assistant.contextDebug.instructions")}
              </p>
            </div>
            <kbd className="rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-bg)] px-3 py-2 font-mono text-xs text-[var(--color-accent-text)]">
              {contextDebugShortcutLabel}{isMacOS ? ` ${t("assistant.contextDebug.macFnHint")}` : ""}
            </kbd>
          </div>
        </section>

        <section className="mt-3 rounded-[var(--radius-lg)] border border-[var(--color-line)] bg-[var(--color-surface)] p-4">
          <h2 className="text-xs font-medium text-[var(--color-fg-muted)]">{t("assistant.contextDebug.paramsTitle")}</h2>
          <div className="mt-3 grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1 text-xs text-[var(--color-fg-subtle)]">
              {t("assistant.contextDebug.ocrModel")}
              <Select
                value={ocrModel}
                onChange={(event) => setOcrModel(event.target.value)}
              >
                {ocrModels.map((model) => (
                  <option key={model.value} value={model.value}>{model.label}</option>
                ))}
              </Select>
            </label>
            <label className="flex flex-col gap-1 text-xs text-[var(--color-fg-subtle)]">
              {t("assistant.contextDebug.maxCaptureSide")}
              <Select
                value={String(maxCaptureSide)}
                onChange={(event) => setMaxCaptureSide(Number(event.target.value))}
              >
                {MAX_CAPTURE_SIDE_OPTIONS.map((side) => (
                  <option key={side} value={side}>{side === 1600 ? t("assistant.contextDebug.sideDefault", { side }) : side}</option>
                ))}
              </Select>
            </label>
          </div>
          <p className="mt-2 text-[11px] leading-4 text-[var(--color-fg-subtle)]">
            {t("assistant.contextDebug.paramsHint")}
          </p>
        </section>

        <div className="mt-4 flex items-center justify-between gap-3">
          <p className={cn("text-sm", status?.tone ?? "text-[var(--color-fg-subtle)]")}>
            {capturing ? t("assistant.contextDebug.capturing") : status ? t(status.labelKey) : t("assistant.contextDebug.waitingFirstCapture")}
          </p>
          <Button size="sm" disabled={!result || capturing} onClick={() => setResult(undefined)}>
            <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
            {t("assistant.contextDebug.clearResults")}
          </Button>
        </div>

        {result && (
          <div className="mt-4 flex flex-col gap-3">
            {result.message && (
              <p role="alert" className="rounded-[var(--radius-md)] bg-[color-mix(in_srgb,var(--color-rec)_12%,transparent)] px-3 py-2 text-xs text-[var(--color-err)]">
                {result.message}
              </p>
            )}
            {result.diagnostics.length > 0 && (
              <ResultSection title={t("assistant.contextDebug.diagnostics")} value={result.diagnostics.join("\n")} />
            )}
            <section className="grid grid-cols-2 gap-x-5 gap-y-3 rounded-[var(--radius-lg)] border border-[var(--color-line)] p-4 text-xs">
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.app")}</span><p className="mt-1 break-words text-[var(--color-fg)]">{result.appName || "—"}</p></div>
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.process")}</span><p className="mt-1 break-words text-[var(--color-fg)]">{result.processName || "—"} {result.processId ? `(PID ${result.processId})` : ""}</p></div>
              <div className="col-span-2"><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.windowTitle")}</span><p className="mt-1 break-words text-[var(--color-fg)]">{result.windowTitle || "—"}</p></div>
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.mode")}</span><p className="mt-1 text-[var(--color-fg)]">{result.captureMethod === "ocr" ? t("assistant.contextDebug.mode.ocr") : t("assistant.contextDebug.mode.nativeText")}</p></div>
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.source")}</span><p className="mt-1 text-[var(--color-fg)]">{result.source || "—"}</p></div>
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.totalElapsed")}</span><p className="mt-1 text-[var(--color-fg)]">{result.elapsedMs} ms</p></div>
              {result.captureMethod === "ocr" && <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.ocrModel")}</span><p className="mt-1 text-[var(--color-fg)]">{ocrModels.find((model) => model.value === result.ocrModel)?.label || result.ocrModel || "—"}</p></div>}
              {result.captureMethod === "ocr" && <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.image")}</span><p className="mt-1 text-[var(--color-fg)]">{result.screenshotWidth && result.screenshotHeight ? `${result.screenshotWidth} × ${result.screenshotHeight}` : "—"}{result.maxCaptureSide ? t("assistant.contextDebug.maxSideNote", { side: result.maxCaptureSide }) : ""}</p></div>}
              {result.captureMethod === "ocr" && <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.timingBreakdown")}</span><p className="mt-1 text-[var(--color-fg)]">{t("assistant.contextDebug.timingValue", { screenshot: result.screenshotElapsedMs, init: result.modelInitMs, ocr: result.ocrElapsedMs })}</p></div>}
              {result.captureMethod === "ocr" && <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.ocrBoxes")}</span><p className="mt-1 text-[var(--color-fg)]">{t("assistant.contextDebug.boxCount", { count: result.ocrBlocks.length })}</p></div>}
              <div><span className="text-[var(--color-fg-subtle)]">{t("assistant.contextDebug.field.result")}</span><p className="mt-1 text-[var(--color-fg)]">{result.truncated ? t("assistant.contextDebug.result.truncated") : t("assistant.contextDebug.result.complete")}</p></div>
            </section>

            {result.captureMethod === "ocr" && result.screenshotDataUrl && (
              <section className="rounded-[var(--radius-lg)] border border-[var(--color-line)] bg-[var(--color-surface)] p-4">
                <div className="flex items-center justify-between gap-3">
                  <h2 className="text-xs font-medium text-[var(--color-fg-muted)]">{t("assistant.contextDebug.screenshotSection")}</h2>
                </div>
                <div className="relative mt-3 overflow-hidden rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-black">
                  <img src={result.screenshotDataUrl} alt={t("assistant.contextDebug.screenshotAlt")} className="block h-auto w-full" />
                  {result.ocrBlocks.map((block, index) => (
                    <div
                      key={`${block.text}-${index}`}
                      title={`${block.text} · ${(block.confidence * 100).toFixed(1)}% · ${block.bounds.left.toFixed(3)},${block.bounds.top.toFixed(3)},${block.bounds.right.toFixed(3)},${block.bounds.bottom.toFixed(3)}`}
                      className="pointer-events-none absolute border border-[var(--color-accent-light)] bg-[color-mix(in_srgb,var(--color-accent)_8%,transparent)]"
                      style={{
                        left: `${block.bounds.left * 100}%`,
                        top: `${block.bounds.top * 100}%`,
                        width: `${(block.bounds.right - block.bounds.left) * 100}%`,
                        height: `${(block.bounds.bottom - block.bounds.top) * 100}%`,
                      }}
                    />
                  ))}
                </div>
              </section>
            )}

            <ResultSection title={t("assistant.contextDebug.section.formattedContext")} value={result.formattedContext} />
            {result.captureMethod === "nativeText" ? (
              <>
                <ResultSection title={t("assistant.contextDebug.section.selectedText")} value={result.selectedText} />
                <ResultSection title={t("assistant.contextDebug.section.focusedText")} value={result.focusedText} />
                <ResultSection title={t("assistant.contextDebug.section.caretContext")} value={result.caretContext} />
                <ResultSection title={t("assistant.contextDebug.section.visibleText", { count: result.visibleText.length })} value={result.visibleText.join("\n")} />
                <ResultSection title={t("assistant.contextDebug.section.documentText", { count: result.documentText.length })} value={result.documentText.join("\n")} />
              </>
            ) : (
              <>
                <ResultSection title={t("assistant.contextDebug.section.ocrText", { count: result.ocrText.length })} value={result.ocrText.join("\n")} />
                <ResultSection
                  title={t("assistant.contextDebug.section.ocrBlocks", { count: result.ocrBlocks.length })}
                  value={result.ocrBlocks.map((block) => (
                    `${(block.confidence * 100).toFixed(1)}% · [${block.bounds.left.toFixed(3)}, ${block.bounds.top.toFixed(3)}, ${block.bounds.right.toFixed(3)}, ${block.bounds.bottom.toFixed(3)}] · ${block.text}`
                  )).join("\n")}
                />
              </>
            )}
          </div>
        )}
      </main>
    </div>
  );
}
