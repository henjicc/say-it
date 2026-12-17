import { useEffect } from "react";
import { useShallow } from "zustand/react/shallow";
import { Check, Download, Pause, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { IconButton } from "@/components/ui/IconButton";
import { Tooltip } from "@/components/ui/Tooltip";
import { useLocalModelProgress, useLocalModels } from "@/features/models/localModels";
import type { LocalPackItem } from "@/features/onboarding/setup";
import { useT } from "@/i18n";

function formatBytes(bytes: number): string {
  return bytes >= 1024 ** 3
    ? `${(bytes / 1024 ** 3).toFixed(1)} GB`
    : `${Math.max(1, Math.round(bytes / 1024 ** 2))} MB`;
}

/**
 * 套餐内多个模型包的一键下载与实时分包进度面板。
 */
export function PackDownloadPanel({
  items,
  titleIdle,
  titleDone,
}: {
  items: readonly LocalPackItem[];
  titleIdle?: string;
  titleDone?: string;
}) {
  const t = useT();
  const resolvedTitleIdle = titleIdle ?? t("onboarding.pack.titleIdle");
  const resolvedTitleDone = titleDone ?? t("onboarding.pack.titleDone");
  const ids = items.map((item) => item.id);
  const { snapshot, packs, downloaded, installing, cancellingIds, load, install, pause, cancel, loadError, packsError } = useLocalModels(
    useShallow((s) => ({
      snapshot: s.snapshot,
      packs: s.packs,
      downloaded: s.downloaded,
      installing: s.installing,
      cancellingIds: s.cancellingIds,
      load: s.load,
      install: s.install,
      pause: s.pause,
      cancel: s.cancel,
      loadError: s.loadError,
      packsError: s.packsError,
    })),
  );
  const { ready, hasPartial, downloading, unavailable, installError } = useLocalModelProgress(ids);
  // 暂停、取消作用于这组里所有正在下载或排队的包。
  const runningIds = ids.filter((id) => installing.includes(id) || snapshot?.plugins.find((entry) => entry.id === id)?.modelPack?.state === "downloading");
  const stopping = runningIds.some((id) => cancellingIds.includes(id));

  useEffect(() => {
    void load();
  }, [load]);

  const error = installError || loadError || packsError;

  return (
    <div className="space-y-3 border-t border-[var(--color-line)] pt-4">
      <div className="flex h-7 items-center justify-between gap-3">
        <div className="text-[13px] font-medium text-[var(--color-fg)]">
          {ready ? resolvedTitleDone : downloading ? t("onboarding.pack.downloadingTitle") : resolvedTitleIdle}
        </div>
        {ready ? (
          <span className="inline-flex items-center gap-1 text-xs font-medium text-[var(--color-ok)]">
            <Check className="h-3.5 w-3.5" aria-hidden />
            {t("onboarding.pack.allReady")}
          </span>
        ) : downloading ? (
          <div className="flex items-center gap-1">
            <span className="mr-1 text-xs font-medium text-[var(--color-accent-text)]">
              {t("onboarding.pack.downloading")}
            </span>
            {runningIds.length > 0 && (
              <>
                <Tooltip content={t("onboarding.pack.pauseTooltip")}>
                  <IconButton
                    size="sm"
                    variant="text"
                    title=""
                    disabled={stopping}
                    label={t("onboarding.pack.pauseLabel")}
                    onClick={() => runningIds.forEach((id) => void pause(id))}
                  >
                    <Pause className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                  </IconButton>
                </Tooltip>
                <Tooltip content={t("onboarding.pack.cancelTooltip")}>
                  <IconButton
                    size="sm"
                    variant="dangerText"
                    title=""
                    disabled={stopping}
                    label={t("onboarding.pack.cancelLabel")}
                    onClick={() => runningIds.forEach((id) => void cancel(id))}
                  >
                    <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                  </IconButton>
                </Tooltip>
              </>
            )}
          </div>
        ) : (
          <Button
            size="sm"
            variant="primary"
            disabled={unavailable}
            onClick={() => void install(ids)}
            className="h-7 px-3.5 text-xs"
          >
            <Download className="h-3.5 w-3.5" aria-hidden />
            {installError
              ? t("onboarding.pack.redownload")
              : hasPartial
                ? t("onboarding.pack.resume")
                : t("onboarding.pack.start")}
          </Button>
        )}
      </div>

      <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
        {items.map((item) => {
          const plugin = snapshot?.plugins.find((entry) => entry.id === item.id);
          const pack = packs?.find((entry) => entry.id === item.id);
          const isReady = plugin?.modelPack?.state === "ready";
          const totalBytes = pack?.sizeBytes ?? 0;
          const doneBytes = isReady
            ? totalBytes
            : (downloaded[item.id] ?? plugin?.modelPack?.downloadedBytes ?? plugin?.modelPack?.readyBytes ?? 0);
          const pct = isReady
            ? 100
            : totalBytes > 0
              ? Math.min(99, Math.round((doneBytes / totalBytes) * 100))
              : 0;
          const sizeLabel = totalBytes > 0 ? formatBytes(totalBytes) : item.fallbackSize;

          return (
            <div key={item.id} className="space-y-1.5 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2.5">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="truncate text-[var(--color-fg)]">{item.name}</span>
                <span
                  className={
                    isReady
                      ? "shrink-0 font-mono font-medium text-[var(--color-ok)]"
                      : "shrink-0 font-mono text-[var(--color-fg-muted)]"
                  }
                >
                  {isReady
                    ? t("onboarding.pack.done")
                    : pct > 0
                      ? (downloading ? `${pct}%` : installError ? `${pct}%` : t("onboarding.pack.pausedPct", { pct }))
                      : sizeLabel}
                </span>
              </div>
              <div className="h-1 overflow-hidden rounded-full bg-[var(--color-line)]">
                <div
                  className="h-full rounded-full transition-[width] duration-200"
                  style={{
                    width: `${pct}%`,
                    backgroundColor: isReady ? "var(--color-ok)" : "var(--color-accent)",
                  }}
                />
              </div>
            </div>
          );
        })}
      </div>

      {!ready && (
        <p className="text-xs text-[var(--color-fg-faint)]">
          {t("onboarding.pack.offlineDropHint")}
        </p>
      )}
      {unavailable && (
        <p role="alert" className="text-xs text-[var(--color-err)]">
          {t("onboarding.pack.unavailable")}
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs text-[var(--color-err)]">
          {error}
        </p>
      )}
    </div>
  );
}
