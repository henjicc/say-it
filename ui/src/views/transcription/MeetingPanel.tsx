import { useEffect, useRef, useState } from "react";
import { useT } from "@/i18n";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { adoptTranscriptionJob } from "@/features/transcription/controller";
import { useFilePick } from "@/features/transcription/filePicker";
import { CMD, cmd, type MeetingRecordingFile, type MeetingStatus } from "@/lib/tauri";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";

function formatElapsed(ms: number) {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = String(Math.floor((total % 3600) / 60)).padStart(2, "0");
  const seconds = String(total % 60).padStart(2, "0");
  return hours ? `${hours}:${minutes}:${seconds}` : `${minutes}:${seconds}`;
}

/**
 * 同时录麦克风和系统声音；停止后录音交给「文件」识别。
 * 简单模式没有转写的子导航，不显示跳到「识别」设置的那一行。
 */
export function MeetingPanel({ simple = false }: { simple?: boolean } = {}) {
  const t = useT();
  const model = useTranscriptionStore((s) => s.params.model);
  const diarizationEnabled = useTranscriptionStore((s) => s.params.diarizationEnabled);
  const setTab = useTranscriptionStore((s) => s.setTab);
  const setSelectedFile = useTranscriptionStore((s) => s.setSelectedFile);
  const [status, setStatus] = useState<MeetingStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  /** 不是错误的提示，例如录音已保存但没有自动识别的原因。 */
  const [notice, setNotice] = useState("");
  const [now, setNow] = useState(() => Date.now());
  const { message: fileMessage, loadFileInfo } = useFilePick(setSelectedFile);

  const refresh = () =>
    cmd<MeetingStatus>(CMD.getMeetingStatus).then((next) => {
      setStatus(next);
      return next;
    });
  useEffect(() => {
    refresh().catch((reason: unknown) => setMessage(String(reason)));
  }, []);

  /** 录音保存之后：没有自动识别就说明原因，否则接上后端已经开始的识别任务。 */
  const showSaved = async (file: MeetingRecordingFile) => {
    if (!file.jobId) {
      // 已有识别在进行（不打断它、也不换掉它的文件）或没能开始识别。
      setNotice(
        file.warning
          ? t("transcription.meeting.savedWithWarning", { warning: file.warning, path: file.path })
          : t("transcription.meeting.saved", { path: file.path }),
      );
      return;
    }
    if (file.warning) setNotice(t("transcription.meeting.warningNotice", { warning: file.warning }));
    await loadFileInfo(file.path);
    await adoptTranscriptionJob(file.jobId);
    if (!file.warning) setTab("transcribe");
  };

  // 录制中每秒刷新计时，同时拉一次状态，一路断开时及时提示。
  // 录制也可能从屏幕上的录制条停止：等后端保存完，再按它给出的录音和任务接上。
  const recording = status?.recording ?? false;
  const watching = recording || (status?.stopping ?? false);
  const stoppingHere = useRef(false);
  useEffect(() => {
    if (!watching) return;
    const timer = window.setInterval(() => {
      setNow(Date.now());
      refresh()
        .then((next) => {
          if (next.recording || next.stopping || stoppingHere.current) return;
          if (next.lastError) setMessage(next.lastError);
          if (next.lastFile) return showSaved(next.lastFile);
        })
        .catch((reason: unknown) => setMessage(String(reason)));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [watching]);

  const start = async () => {
    setBusy(true);
    setMessage("");
    setNotice("");
    try {
      setStatus(await cmd<MeetingStatus>(CMD.meetingStart));
      setNow(Date.now());
    } catch (reason) {
      setMessage(String(reason));
    } finally {
      setBusy(false);
    }
  };

  const stop = async () => {
    setBusy(true);
    stoppingHere.current = true;
    setMessage("");
    setNotice("");
    try {
      // 识别由后端在保存录音后直接开始，用的是已保存的识别设置，停止后马上关掉主窗口也不会落下。
      const file = await cmd<MeetingRecordingFile>(CMD.meetingStop);
      setStatus({ recording: false, startedAtMs: null, warning: null, stopping: false, lastFile: file, lastError: null });
      await showSaved(file);
    } catch (reason) {
      setMessage(String(reason));
      await refresh().catch(() => {});
    } finally {
      stoppingHere.current = false;
      setBusy(false);
    }
  };

  const error = message || fileMessage;
  const info = notice || status?.warning || "";
  const rowMessage = error
    ? <span role="alert" className="text-[var(--color-err)]">{error}</span>
    : info
      ? <span role="status" className="text-[var(--color-fg-muted)]">{info}</span>
      : undefined;
  return (
    <Group>
      <Row
        label={t("transcription.meeting.recordLabel")}
        hint={t("transcription.meeting.recordHint")}
        message={rowMessage}
      >
        {recording && status?.startedAtMs && (
          <span role="timer" aria-label={t("transcription.meeting.elapsedAria")} className="font-mono text-[13px] tabular-nums text-[var(--color-fg-muted)]">
            {formatElapsed(now - status.startedAtMs)}
          </span>
        )}
        {recording ? (
          <Button size="sm" variant="danger" disabled={busy} onClick={() => void stop()}>{t("transcription.meeting.stopAction")}</Button>
        ) : (
          <Button size="sm" variant="primary" disabled={busy || !status || status.stopping} onClick={() => void start()}>{t("transcription.meeting.startAction")}</Button>
        )}
      </Row>
      {!simple && (
        <Row label={t("transcription.meeting.diarizationLabel")}>
          <Button size="sm" variant="text" onClick={() => setTab("settings")}>{diarizationEnabled ? t("transcription.meeting.diarizationOn") : t("transcription.meeting.diarizationOff")}</Button>
        </Row>
      )}
      <Row label={t("transcription.meeting.recordingsLabel")}>
        <Button size="sm" variant="text" onClick={() => void cmd(CMD.openMeetingRecordings).catch((reason: unknown) => setMessage(String(reason)))}>{t("transcription.meeting.openFolder")}</Button>
      </Row>
    </Group>
  );
}
