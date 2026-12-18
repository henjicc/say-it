import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { notify, notifyError } from "@/store/useToastStore";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { Button } from "@/components/ui/Button";
import { CheckField } from "@/components/ui/Field";
import { Group, Row, SliderRow } from "@/components/ui/Group";
import { Meter } from "@/components/ui/Meter";
import { Modal } from "@/components/ui/Modal";
import { RangeInput } from "@/components/ui/RangeInput";
import { useConfirm } from "@/components/ui/useConfirm";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/clipboard";
import { useT } from "@/i18n";
import { CMD, cmd, cmdSilent, type DiagnosticStatus } from "@/lib/tauri";
import { setQueryData, useCachedQuery } from "@/hooks/useCachedQuery";
import { diagnosticStatusQuery } from "@/features/app/pageQueries";
import { useAppSettings } from "@/store/useAppSettingsStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import { updateDiagnosticsPrefs } from "@/store/useDeveloperStore";
import { useAudioStore, type PlaybackTrack } from "@/store/useAudioStore";
import { parseSubtitleSource, useSubtitleStore } from "@/store/useSubtitleStore";
import { dspDefaults } from "@/lib/audio-dsp";
import * as lab from "@/features/audio/lab";
import { micLevelFraction, useMicLevel } from "@/features/audio/useMicLevel";

const toneClass: Record<string, string> = {
  "": "text-[var(--color-fg-subtle)]",
  ok: "text-[var(--color-ok)]",
  err: "text-[var(--color-err)]",
};

const fmtGainDb = (v: number) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`;

const fmt = {
  targetLufs: (v: number) => `${v.toFixed(1)} LUFS`,
  maxGainDb: (v: number) => `${v.toFixed(1)} dB`,
  peakLimitDbfs: (v: number) => `${v.toFixed(1)} dB`,
  bassGainDb: fmtGainDb,
  trebleGainDb: fmtGainDb,
};

const fmtThreshold = (value: number) => value.toFixed(4);

export { diagnosticStatusQuery };

export function DiagnosticSection() {
  const t = useT();
  const { confirm, dialog } = useConfirm();
  const verboseLogging = useAppSettings((state) => state.settings?.diagnosticsPrefs.verboseLogging === true);
  const { data: status, error: statusError } = useCachedQuery(diagnosticStatusQuery);
  const setStatus = (next: DiagnosticStatus) => setQueryData(diagnosticStatusQuery, next);
  const [includeContent, setIncludeContent] = useState(false);

  useEffect(() => {
    if (statusError) notifyError(statusError);
  }, [statusError]);

  useEffect(() => {
    if (!status?.contentLoggingEnabled) return;
    const timer = window.setTimeout(() => setStatus({
      ...status,
      contentLoggingRemainingSeconds: Math.max(0, status.contentLoggingRemainingSeconds - 1),
      contentLoggingEnabled: status.contentLoggingRemainingSeconds > 1,
    }), 1000);
    return () => window.clearTimeout(timer);
  }, [status]);

  async function updateVerbose(enabled: boolean) {
    try {
      await updateDiagnosticsPrefs({ verboseLogging: enabled });
    } catch (error) {
      notifyError(error);
    }
  }

  async function updateContent(enabled: boolean) {
    if (
      enabled &&
      !(await confirm({
        title: t("settings.diag.contentConfirmTitle"),
        message: t("settings.diag.contentConfirmMessage"),
        confirmLabel: t("settings.diag.contentConfirmAction"),
        danger: false,
      }))
    ) {
      return;
    }
    try {
      setStatus(await cmd<DiagnosticStatus>(CMD.setContentDiagnostics, { enabled }));
    } catch (error) {
      notifyError(error);
    }
  }

  async function clearLogs() {
    if (
      !(await confirm({
        title: t("settings.diag.clearConfirmTitle"),
        message: t("settings.diag.clearConfirmMessage"),
        confirmLabel: t("settings.diag.clearConfirmAction"),
      }))
    ) {
      return;
    }
    try {
      await cmd(CMD.clearDiagnosticLogs);
      setIncludeContent(false);
      setStatus(await cmd<DiagnosticStatus>(CMD.getDiagnosticStatus));
      notify(t("settings.diag.clearedToast"));
    } catch (error) {
      notifyError(error);
    }
  }

  async function copySummary() {
    try {
      const summary = await cmd<string>(CMD.getDiagnosticSummary);
      await copyText(summary);
      notify(t("settings.diag.summaryCopiedToast"));
    } catch (error) {
      notifyError(error);
    }
  }

  async function exportBundle() {
    const destination = await saveDialog({
      defaultPath: "say-it-diagnostics.zip",
      filters: [{ name: t("settings.diag.zipFilterName"), extensions: ["zip"] }],
    });
    if (!destination) return;
    try {
      await cmd(CMD.exportDiagnosticBundle, { destination, includeContent });
      notify(includeContent ? t("settings.diag.exportedWithContent") : t("settings.diag.exported"));
    } catch (error) {
      notifyError(error);
    }
  }

  return (
    <>
      <Group title={t("settings.diag.title")}>
        <Row label={t("settings.diag.verboseLabel")} controlId="diagnostic-verbose-logging">
          <Switch id="diagnostic-verbose-logging" checked={verboseLogging} onChange={(enabled) => void updateVerbose(enabled)} label={t("settings.diag.verboseLabel")} />
        </Row>
        <Row
          label={t("settings.diag.contentLabel")}
          controlId="diagnostic-content-logging"
          hint={t("settings.diag.contentHint")}
          message={status?.contentLoggingEnabled && (
            <span className="text-[var(--color-warn)]">
              {t("settings.diag.contentRemaining", { minutes: Math.ceil(status.contentLoggingRemainingSeconds / 60) })}
            </span>
          )}
        >
          <Switch id="diagnostic-content-logging" checked={status?.contentLoggingEnabled === true} onChange={(enabled) => void updateContent(enabled)} label={t("settings.diag.contentLabel")} />
        </Row>
        <Row label={t("settings.diag.logDirLabel")} controlId="diagnostic-open-directory">
          <Button id="diagnostic-open-directory" size="sm" onClick={() => void cmd(CMD.openDiagnosticDirectory).catch(notifyError)}>{t("settings.diag.openLogDir")}</Button>
        </Row>
        <Row label={t("settings.diag.clearLogsLabel")} controlId="diagnostic-clear-logs">
          <Button id="diagnostic-clear-logs" size="sm" variant="danger" onClick={() => void clearLogs()}>{t("settings.diag.clearLogsButton")}</Button>
        </Row>
        <Row
          label={t("settings.diag.copySummaryLabel")}
          controlId="diagnostic-copy-summary"
          hint={t("settings.diag.copySummaryHint")}
        >
          <Button id="diagnostic-copy-summary" size="sm" onClick={() => void copySummary()}>
            {t("settings.diag.copySummaryButton")}
          </Button>
        </Row>
        <Row
          label={t("settings.diag.exportLabel")}
          controlId="diagnostic-export-bundle"
          hint={t("settings.diag.exportHint")}
          message={includeContent && <span role="alert" className="text-[var(--color-err)]">{t("settings.diag.exportRisk")}</span>}
        >
          <CheckField checked={includeContent} onChange={setIncludeContent}>{t("settings.diag.includeContent")}</CheckField>
          <Button id="diagnostic-export-bundle" size="sm" onClick={() => void exportBundle()}>{t("settings.diag.exportLabel")}</Button>
        </Row>
      </Group>
      {dialog}
    </>
  );
}

export function DataResetSection() {
  const t = useT();
  const [pendingReset, setPendingReset] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");

  // 失败提示必须留在弹窗**里面**。
  //
  // 原本写在弹窗外面的状态行上，而失败时 pendingReset 不会被清掉：弹窗还开着、
  // 遮罩把那行字整个挡住，用户按了「确认重置」之后只看到按钮从「正在重置…」跳回
  // 「确认重置」，得不到任何失败原因。
  function closeDialog() {
    if (busy) return;
    setPendingReset(false);
    setMessage("");
  }

  async function reset() {
    setBusy(true);
    setMessage("");
    try {
      await cmd(CMD.requestDataReset);
    } catch (error) {
      setBusy(false);
      setMessage(String(error));
    }
  }

  return (
    <>
      <Group title={t("settings.reset.title")}>
        <Row
          label={t("settings.reset.rowLabel")}
          controlId="data-reset"
          message={t("settings.reset.rowMessage")}
        >
          <Button id="data-reset" size="sm" variant="danger" onClick={() => setPendingReset(true)}>{t("settings.reset.button")}</Button>
        </Row>
      </Group>
      <Modal
        open={pendingReset}
        onClose={closeDialog}
        title={t("settings.reset.modalTitle")}
        showCloseButton={false}
        className="max-w-[430px]"
        footer={
          <>
            <Button size="sm" variant="dangerHover" disabled={busy} onClick={() => void reset()}>
              {busy ? t("settings.reset.confirmBusy") : t("settings.reset.confirmButton")}
            </Button>
            <Button size="sm" variant="primary" autoFocus disabled={busy} onClick={closeDialog}>{t("settings.reset.cancelButton")}</Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          {t("settings.reset.modalBody")}
        </p>
        {message && (
          <p role="alert" className="mt-4 text-sm text-[var(--color-err)]">
            {t("settings.reset.failed", { error: message })}
          </p>
        )}
      </Modal>
    </>
  );
}

function LevelMeterRow({ value }: { value: number }) {
  const t = useT();
  return (
    <Row label={t("settings.audio.liveLevel")}>
      <Meter value={micLevelFraction(value)} label={t("settings.audio.liveLevel")} kind="level" className="h-2 w-48" />
      <span className="w-20 text-right text-xs tabular-nums text-[var(--color-fg-subtle)]">{value.toFixed(4)}</span>
    </Row>
  );
}

/** 电平轮询放在独立组件里，每 50ms 只重绘这一行，不带动整个分区。 */
function DictationLevelRow() {
  const micDeviceId = useDictPrefs((s) => s.prefs.micDeviceId);
  const { level } = useMicLevel(micDeviceId);
  return <LevelMeterRow value={level} />;
}

function SubtitleLevelRow() {
  const source = useSubtitleStore((s) => s.prefs.source);
  const [level, setLevel] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let timer = 0;
    let ownsSystemAudio = false;
    let systemAudioStarted = false;
    let lastStartAttempt = 0;
    const { kind, deviceName } = parseSubtitleSource(source);
    const tick = async () => {
      try {
        if (kind === "mic") {
          const value = await cmd<number>(CMD.getBackendMicLevel);
          if (!cancelled) setLevel(value || 0);
        } else {
          const now = performance.now();
          if (!systemAudioStarted && (lastStartAttempt === 0 || now - lastStartAttempt >= 500)) {
            lastStartAttempt = now;
            const started = await cmd<{ reused?: boolean }>(CMD.startBackendSystemAudio, { deviceName });
            if (cancelled) {
              if (!started.reused) cmdSilent(CMD.releaseBackendSystemAudio);
              return;
            }
            systemAudioStarted = true;
            if (!started.reused) ownsSystemAudio = true;
          }
          const value = await cmd<number>(CMD.getBackendSystemAudioLevel);
          if (!cancelled) setLevel(value || 0);
        }
      } catch {
        if (!cancelled) setLevel(0);
      }
      if (!cancelled) timer = window.setTimeout(tick, 50);
    };
    tick();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      if (ownsSystemAudio) cmdSilent(CMD.releaseBackendSystemAudio);
    };
  }, [source]);

  return <LevelMeterRow value={level} />;
}

function SilenceDisconnectSection() {
  const t = useT();
  const dictPrefs = useDictPrefs((s) => s.prefs);
  const patchDictPrefs = useDictPrefs((s) => s.patch);
  const fmtMs = (value: number) => t("settings.audio.secondsUnit", { value: (value / 1000).toFixed(1) });

  return (
    <>
      <Group title={t("settings.audio.silenceTitle")} description={t("settings.audio.silenceDesc")}>
        <Row label={t("settings.audio.dictation")}>
          <Switch
            checked={dictPrefs.dictationSilenceDisconnectEnabled}
            onChange={(value) => patchDictPrefs({ dictationSilenceDisconnectEnabled: value })}
            label={t("settings.audio.dictationSilenceLabel")}
          />
        </Row>
        <SliderRow
          label={t("settings.audio.silenceDuration")}
          min={1000}
          max={30000}
          step={500}
          defaultValue={5000}
          inputScale={0.001}
          value={dictPrefs.dictationSilenceDisconnectMs}
          format={fmtMs}
          onChange={(value) => patchDictPrefs({ dictationSilenceDisconnectMs: value })}
        />
        <SliderRow
          label={t("settings.audio.silenceThreshold")}
          min={0.0001}
          max={0.1}
          step={0.0001}
          defaultValue={0.0001}
          value={dictPrefs.dictationSilenceThreshold}
          format={fmtThreshold}
          onChange={(value) => patchDictPrefs({ dictationSilenceThreshold: value })}
        />
        <DictationLevelRow />
      </Group>
      <Group>
        <Row label={t("settings.audio.subtitles")}>
          <Switch
            checked={dictPrefs.subtitleSilenceDisconnectEnabled}
            onChange={(value) => patchDictPrefs({ subtitleSilenceDisconnectEnabled: value })}
            label={t("settings.audio.subtitlesSilenceLabel")}
          />
        </Row>
        <SliderRow
          label={t("settings.audio.silenceDuration")}
          min={1000}
          max={30000}
          step={500}
          defaultValue={5000}
          inputScale={0.001}
          value={dictPrefs.subtitleSilenceDisconnectMs}
          format={fmtMs}
          onChange={(value) => patchDictPrefs({ subtitleSilenceDisconnectMs: value })}
        />
        <SliderRow
          label={t("settings.audio.silenceThreshold")}
          min={0.0001}
          max={0.1}
          step={0.0001}
          defaultValue={0.0001}
          value={dictPrefs.subtitleSilenceThreshold}
          format={fmtThreshold}
          onChange={(value) => patchDictPrefs({ subtitleSilenceThreshold: value })}
        />
        <SubtitleLevelRow />
      </Group>
    </>
  );
}

/** 叠在波形上的播放头：只在本音轨播放时按帧移动，直接改样式，不触发 React 渲染。 */
function Playhead({ track }: { track: PlaybackTrack }) {
  const playback = useAudioStore((s) => (s.playback?.track === track ? s.playback : null));
  const lineRef = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const line = lineRef.current;
    if (!line || !playback) return;
    const place = () => { line.style.left = `${lab.playbackProgress() * 100}%`; };
    place();
    if (playback.paused) return;
    let frame = requestAnimationFrame(function step() {
      place();
      frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [playback]);

  if (!playback) return null;
  return <span ref={lineRef} aria-hidden className="pointer-events-none absolute inset-y-0 w-0.5 -translate-x-1/2 bg-[var(--color-accent)]" />;
}

function PlayButton({ track, label, disabled }: { track: PlaybackTrack; label: string; disabled: boolean }) {
  const t = useT();
  const playback = useAudioStore((s) => (s.playback?.track === track ? s.playback : null));
  const playing = playback && !playback.paused;
  return (
    <Button size="sm" variant={playback ? "primary" : undefined} disabled={disabled} onClick={() => void lab.togglePlay(track)}>
      {playing
        ? t("settings.audio.pauseTrack", { label })
        : playback
          ? t("settings.audio.resumeTrack", { label })
          : t("settings.audio.playTrack", { label })}
    </Button>
  );
}

function AudioLabSections() {
  const t = useT();
  const prefs = useDictPrefs((s) => s.prefs);
  const patch = useDictPrefs((s) => s.patch);
  const { recording, recInfo, recTone, canPlay, meters, labStatus, labStatusTone } = useAudioStore(
    useShallow((s) => ({
      recording: s.recording,
      recInfo: s.recInfo,
      recTone: s.recTone,
      canPlay: s.canPlay,
      meters: s.meters,
      labStatus: s.labStatus,
      labStatusTone: s.labStatusTone,
    })),
  );
  const origRef = useRef<HTMLCanvasElement>(null);
  const procRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    lab.setCanvases(origRef.current, procRef.current);
    return () => {
      lab.setCanvases(null, null);
      lab.stopPlayback();
    };
  }, []);

  const onParam = (key: keyof typeof fmt, value: number) => {
    patch({ [key]: value });
    lab.paramChanged();
  };

  const reset = () => {
    patch({ ...dspDefaults });
    lab.resetParams();
  };

  return (
    <>
      <Group
        title={t("settings.audio.loudnessTitle")}
        description={t("settings.audio.loudnessDesc")}
        right={<Button size="sm" variant="text" onClick={reset}>{t("settings.audio.restoreDefault")}</Button>}
      >
        <SliderRow
          label={t("settings.audio.targetLufs")}
          hint={t("settings.audio.targetLufsHint")}
          min={-30} max={-14} step={0.5} defaultValue={dspDefaults.targetLufs} value={prefs.targetLufs} format={fmt.targetLufs} onChange={(v) => onParam("targetLufs", v)}
        />
        <SliderRow
          label={t("settings.audio.maxGain")}
          hint={t("settings.audio.maxGainHint")}
          min={0} max={80} step={1} defaultValue={dspDefaults.maxGainDb} value={prefs.maxGainDb} format={fmt.maxGainDb} onChange={(v) => onParam("maxGainDb", v)}
        />
        <SliderRow label={t("settings.audio.peakLimit")} min={-6} max={-0.5} step={0.5} defaultValue={dspDefaults.peakLimitDbfs} value={prefs.peakLimitDbfs} format={fmt.peakLimitDbfs} onChange={(v) => onParam("peakLimitDbfs", v)} />
        {labStatus && <p role="status" className={cn("py-3 text-xs", toneClass[labStatusTone])}>{labStatus}</p>}
      </Group>

      <Group title={t("settings.audio.eqTitle")} description={t("settings.audio.eqDesc")}>
        <SliderRow label={t("settings.audio.bassGain")} min={-12} max={12} step={0.5} defaultValue={dspDefaults.bassGainDb} value={prefs.bassGainDb} format={fmt.bassGainDb} onChange={(v) => onParam("bassGainDb", v)} />
        <SliderRow label={t("settings.audio.trebleGain")} min={-12} max={12} step={0.5} defaultValue={dspDefaults.trebleGainDb} value={prefs.trebleGainDb} format={fmt.trebleGainDb} onChange={(v) => onParam("trebleGainDb", v)} />
      </Group>

      <Group title={t("settings.audio.labTitle")} description={t("settings.audio.labDesc")}>
        <Row label={t("settings.audio.previewRow")} message={recInfo && <span className={toneClass[recTone]}>{recInfo}</span>}>
          <Button size="sm" variant={recording ? "danger" : "primary"} onClick={lab.toggleRecord}>
            {recording ? t("settings.audio.stopRecord") : t("settings.audio.startRecord")}
          </Button>
          <PlayButton track="original" label={t("settings.audio.trackOriginal")} disabled={!canPlay} />
          <PlayButton track="processed" label={t("settings.audio.trackProcessed")} disabled={!canPlay} />
        </Row>
        <div className="flex flex-col gap-3 p-3.5">
          <div className="grid grid-cols-1 gap-2 text-xs text-[var(--color-fg-muted)] sm:grid-cols-3">
            <div>{t("settings.audio.meterOriginal")}LUFS <b className="text-[var(--color-fg)]">{meters.olufs}</b>｜RMS <b className="text-[var(--color-fg)]">{meters.orms}</b> dB｜{t("settings.audio.meterPeak")} <b className="text-[var(--color-fg)]">{meters.opeak}</b> dB</div>
            <div>{t("settings.audio.meterProcessed")}LUFS <b className="text-[var(--color-fg)]">{meters.plufs}</b>｜RMS <b className="text-[var(--color-fg)]">{meters.prms}</b> dB｜{t("settings.audio.meterPeak")} <b className="text-[var(--color-fg)]">{meters.ppeak}</b> dB</div>
            <div>{t("settings.audio.meterClip")}<b className="text-[var(--color-fg)]">{meters.clip}</b></div>
          </div>
          <div>
            <div className="text-xs text-[var(--color-fg-subtle)]">{t("settings.audio.origWaveform")}</div>
            <div className="relative mt-1">
              <canvas ref={origRef} width={860} height={90} className="block w-full rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg)]" />
              <Playhead track="original" />
            </div>
          </div>
          <div>
            <div className="text-xs text-[var(--color-fg-subtle)]">{t("settings.audio.procWaveform")}</div>
            <div className="relative mt-1">
              <canvas ref={procRef} width={860} height={90} className="block w-full rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg)]" />
              <Playhead track="processed" />
            </div>
          </div>
        </div>
      </Group>
    </>
  );
}

/** 音频处理：静音断流、响度降噪、均衡与试听。 */
export function AudioProcessingPanel() {
  return (
    <InspectorBody>
      <SilenceDisconnectSection />
      <AudioLabSections />
    </InspectorBody>
  );
}
