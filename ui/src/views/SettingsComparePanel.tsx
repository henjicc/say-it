import { useEffect } from "react";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { StatusBar } from "@/components/ui/StatusBar";
import { ModelGrid } from "@/components/compare/ModelGrid";
import { SourcePicker } from "@/components/compare/SourcePicker";
import { hardAbortCompare, startCompare, stopCompare } from "@/features/compare/controller";
import { useT, type MessageKey } from "@/i18n";
import { useCompareStore, type ComparePhase } from "@/store/useCompareStore";

const PHASE_LABEL_KEY: Record<ComparePhase, MessageKey> = {
  idle: "settings.compare.phase.idle",
  recording: "settings.compare.phase.recording",
  playing: "settings.compare.phase.playing",
  finalizing: "settings.compare.phase.finalizing",
};

const MAIN_LABEL_KEY: Record<ComparePhase, MessageKey> = {
  idle: "settings.compare.main.idle",
  recording: "settings.compare.main.recording",
  playing: "settings.compare.main.playing",
  finalizing: "settings.compare.main.finalizing",
};

export function SettingsComparePanel() {
  const t = useT();
  const phase = useCompareStore((s) => s.phase);
  const globalError = useCompareStore((s) => s.globalError);
  const playbackProgress = useCompareStore((s) => s.playbackProgress);
  const sourceMode = useCompareStore((s) => s.prefs.sourceMode);

  useEffect(() => {
    return () => {
      if (useCompareStore.getState().phase !== "idle") {
        void hardAbortCompare();
      }
    };
  }, []);

  const onMainClick = () => {
    if (phase === "idle") void startCompare();
    else void stopCompare();
  };

  return (
    <InspectorBody>
      <SourcePicker />
      <ModelGrid />

      {globalError && <StatusBar tone="err" message={globalError} variant="inline" />}
      {phase !== "idle" && <StatusBar tone={phase === "finalizing" ? "info" : "running"} message={t(PHASE_LABEL_KEY[phase])} />}

      {sourceMode === "upload" && playbackProgress && playbackProgress.durationMs > 0 && (
        <div className="h-1.5 overflow-hidden rounded-[var(--radius-pill)] bg-[var(--color-surface-strong)]">
          <div
            className="h-full rounded-[var(--radius-pill)] bg-[var(--color-accent)] transition-[width]"
            style={{ width: `${Math.min(100, (playbackProgress.currentMs / playbackProgress.durationMs) * 100)}%` }}
          />
        </div>
      )}

      <div className="flex flex-wrap items-center gap-3">
        <Button variant="primary" onClick={onMainClick}>
          {t(MAIN_LABEL_KEY[phase])}
        </Button>
        <span className="text-xs text-[var(--color-fg-subtle)]">{t("settings.compare.costNote")}</span>
      </div>
    </InspectorBody>
  );
}
