import { useEffect, useRef } from "react";
import { StatusDot } from "@/components/ui/StatusDot";
import { useT, type MessageKey } from "@/i18n";
import type { CompareCellRuntime, CompareCellStatus } from "@/store/useCompareStore";

const STATUS_KEY: Record<CompareCellStatus, MessageKey> = {
  idle: "models.compare.status.idle",
  queued: "models.compare.status.queued",
  connecting: "models.compare.status.connecting",
  streaming: "models.compare.status.streaming",
  uploading: "models.compare.status.uploading",
  recognizing: "models.compare.status.recognizing",
  done: "models.compare.status.done",
  error: "models.compare.status.error",
};

const STATUS_TONE: Record<CompareCellStatus, "ok" | "err" | "warn" | "idle" | "rec"> = {
  idle: "idle",
  queued: "idle",
  connecting: "warn",
  streaming: "rec",
  uploading: "warn",
  recognizing: "warn",
  done: "ok",
  error: "err",
};

export function ResultCard({ runtime }: { runtime?: CompareCellRuntime }) {
  const t = useT();
  const status = runtime?.status || "idle";
  const text = runtime?.text || "";
  const bodyRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (status !== "streaming" || !bodyRef.current) return;
    bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
  }, [text, status]);

  return (
    <div className="relative">
      <div
        ref={bodyRef}
        className="h-48 overflow-y-auto whitespace-pre-wrap rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-3 pb-8 text-sm text-[var(--color-fg-muted)]"
      >
        {runtime?.errorMessage && <p className="mb-1 text-xs text-[var(--color-err)]">{runtime.errorMessage}</p>}
        {text || "—"}
      </div>
      <div className="pointer-events-none absolute bottom-2 right-2 flex items-center gap-1.5 rounded-[var(--radius-pill)] border border-[var(--color-line)] bg-[var(--color-surface-strong)] px-2 py-0.5">
        <StatusDot tone={STATUS_TONE[status]} />
        <span className="text-xs text-[var(--color-fg-subtle)]">{t(STATUS_KEY[status])}</span>
      </div>
    </div>
  );
}
