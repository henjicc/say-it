import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import {
  Check,
  Copy,
  Download,
  FileAudio,
  FileText,
  FolderOpen,
  Mic,
  Search,
  Sparkles,
  Square,
  Star,
  Upload,
} from "lucide-react";
import { useT, type MessageKey } from "@/i18n";
import { TimelineWeaveLoader } from "@/components/transcription/TimelineWeaveLoader";
import { AudioTransportBar } from "@/components/ui/AudioTransportBar";
import { Button } from "@/components/ui/Button";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Row } from "@/components/ui/Group";
import { Modal } from "@/components/ui/Modal";
import { ScrollFade } from "@/components/ui/ScrollFade";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { CMD, cmd, type MeetingRecordingFile, type MeetingStatus } from "@/lib/tauri";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import {
  adoptTranscriptionJob,
  cancelTranscription,
  currentCustomTerms,
  openProviderSettings,
  startTranscription,
  updateSubtitleFormat,
} from "@/features/transcription/controller";
import {
  fileRecognitionIssue,
  formatSize,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import { applyLocalRulesToPlainText } from "@/features/transcription/localOptimize";
import { formatTypography, plainText } from "@/features/transcription/subtitles";
import { loadAudioWaveform } from "@/features/transcription/waveformLoader";
import type { WaveformColumn } from "@/components/transcription/subtitle-editor/waveform";
import { useDictPrefs } from "@/store/useDictPrefs";
import { notify, notifyError } from "@/store/useToastStore";
import { useTranscriptionStore, type TranscriptionResult } from "@/store/useTranscriptionStore";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";
import { SimpleSplit } from "./SimpleSplit";

type InputMode = "upload" | "liveRec";
type ViewTab = "dialogue" | "summary";

const INPUT_TABS: Array<{ key: InputMode; labelKey: MessageKey; icon: React.ReactNode }> = [
  { key: "upload", labelKey: "transcription.simple.inputTab.upload", icon: <Download className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "liveRec", labelKey: "transcription.simple.inputTab.liveRec", icon: <Mic className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
];

const RATE_OPTIONS = [0.75, 1, 1.25, 1.5, 2] as const;
const SPEAKER_COLORS = ["#2563eb", "#059669", "#d97706", "#7c3aed", "#e11d48", "#0891b2"] as const;

interface DialogueSegment {
  id: string;
  speakerKey: string | null;
  beginMs: number;
  endMs: number;
  text: string;
}

function formatShortClock(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(totalSec / 3600);
  const minutes = Math.floor((totalSec % 3600) / 60);
  const seconds = totalSec % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
  }
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

function parseTimestampTokenMs(token: string): number | null {
  const parts = token.split(":").map((part) => Number(part));
  if (parts.some((n) => !Number.isFinite(n))) return null;
  if (parts.length === 2) return (parts[0] * 60 + parts[1]) * 1000;
  if (parts.length === 3) return (parts[0] * 3600 + parts[1] * 60 + parts[2]) * 1000;
  return null;
}

function speakerColor(speakerKey: string | null, allKeys: string[]): string {
  if (!speakerKey) return "var(--color-accent)";
  const idx = allKeys.indexOf(speakerKey);
  return SPEAKER_COLORS[(idx >= 0 ? idx : 0) % SPEAKER_COLORS.length];
}

function buildDialogueSegments(
  result: TranscriptionResult | null,
  options: { smartFormat: boolean; localRulesEnabled: boolean; localRules: ReturnType<typeof useDictPrefs.getState>["prefs"]["localRules"]; customTerms: string[] },
): DialogueSegment[] {
  if (!result) return [];
  const sentences = (result.transcripts || []).flatMap((t) => t.sentences || []);
  const clean = (raw: string) => {
    const step1 = options.smartFormat
      ? formatTypography(raw, { stripTrailingPunctuation: false, customTerms: options.customTerms })
      : raw;
    return options.localRulesEnabled
      ? applyLocalRulesToPlainText(step1, options.localRules)
      : step1;
  };

  if (sentences.length === 0) {
    const raw = plainText(result, { smartFormat: options.smartFormat, customTerms: options.customTerms });
    const text = options.localRulesEnabled ? applyLocalRulesToPlainText(raw, options.localRules) : raw;
    return text.trim()
      ? [{ id: "seg-0", speakerKey: null, beginMs: 0, endMs: result.durationMs ?? 0, text: text.trim() }]
      : [];
  }

  const out: DialogueSegment[] = [];
  for (const s of sentences) {
    const sp = s.speakerId === null || s.speakerId === undefined || String(s.speakerId).trim() === ""
      ? null
      : String(s.speakerId).trim();
    const piece = clean(s.text || "");
    if (!piece.trim()) continue;
    const prev = out[out.length - 1];
    // 同一说话人且停顿小于 3 秒、当前段落未过长时合并为自然段落，阅读更舒适。
    const canMerge =
      prev &&
      prev.speakerKey === sp &&
      s.beginTime - prev.endMs < 3000 &&
      prev.text.length + piece.length < 180;
    if (canMerge) {
      prev.text += piece;
      prev.endMs = Math.max(prev.endMs, s.endTime);
    } else {
      out.push({
        id: `seg-${out.length}`,
        speakerKey: sp,
        beginMs: Math.max(0, s.beginTime || 0),
        endMs: Math.max(s.beginTime || 0, s.endTime || 0),
        text: piece,
      });
    }
  }
  return out;
}

/**
 * 简单模式「录音转写」：
 * 面向会议录音、电话录音与访谈整理。
 * 左侧「上传文件 / 实时录音（双轨会议录制，停止后自动识别并区分说话人）」，
 * 右侧提供对话原文（说话人批量改名、点句回放原声、重点标星）、AI 纪要、极简「导出」菜单与全站统一波形播放器。
 */
export function SimpleTranscriptWorkspace({ active = true }: { active?: boolean } = {}) {
  const t = useT();
  useModelCatalogRevision();
  const { hasApiKey } = useTranscriptionSettings();
  const selectedFile = useTranscriptionStore((s) => s.selectedFile);
  const setSelectedFile = useTranscriptionStore((s) => s.setSelectedFile);
  const params = useTranscriptionStore((s) => s.params);
  const setParams = useTranscriptionStore((s) => s.setParams);
  const subtitleFormat = useTranscriptionStore((s) => s.subtitleFormat);
  const stage = useTranscriptionStore((s) => s.stage);
  const statusText = useTranscriptionStore((s) => s.statusText);
  const errorMessage = useTranscriptionStore((s) => s.errorMessage);
  const result = useTranscriptionStore((s) => s.result);
  const jobId = useTranscriptionStore((s) => s.jobId);
  const summary = useTranscriptionStore((s) => s.summary);
  const localRules = useDictPrefs((s) => s.prefs.localRules);

  const [inputMode, setInputMode] = useState<InputMode>("upload");
  const [inputDir, setInputDir] = useState<SlideDirection>(0);
  const [viewTab, setViewTab] = useState<ViewTab>("dialogue");
  const [searchQuery, setSearchQuery] = useState("");
  const [onlyStarred, setOnlyStarred] = useState(false);
  const [starredIds, setStarredIds] = useState<Record<string, boolean>>({});
  const [speakerNames, setSpeakerNames] = useState<Record<string, string>>({});
  const [renamingSpeaker, setRenamingSpeaker] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [rulesModalOpen, setRulesModalOpen] = useState(false);

  // 极简「导出」弹层
  const [exportOpen, setExportOpen] = useState(false);
  const [exportIncludeTime, setExportIncludeTime] = useState(true);
  const [exportIncludeSpeaker, setExportIncludeSpeaker] = useState(true);
  const exportMenuRef = useRef<HTMLDivElement>(null);

  // 文件选择 & 拖拽
  const { pickState, message: fileMessage, loadFileInfo, pickFile } = useFilePick(setSelectedFile);
  const dragActive = useFileDrop(loadFileInfo, active && inputMode === "upload");

  // 实时录音（复用后端双轨会议录制：麦克风 + 系统音频）
  const [meetingStatus, setMeetingStatus] = useState<MeetingStatus | null>(null);
  const [meetingBusy, setMeetingBusy] = useState(false);
  const [meetingError, setMeetingError] = useState("");
  const [meetingNotice, setMeetingNotice] = useState("");
  const [clockNow, setClockNow] = useState(() => Date.now());
  const stoppingHereRef = useRef(false);

  const refreshMeeting = useCallback(
    () =>
      cmd<MeetingStatus>(CMD.getMeetingStatus).then((next) => {
        setMeetingStatus(next);
        return next;
      }),
    [],
  );

  useEffect(() => {
    refreshMeeting().catch(() => undefined);
  }, [refreshMeeting]);

  const handleSavedMeeting = useCallback(
    async (file: MeetingRecordingFile) => {
      if (!file.jobId) {
        setMeetingNotice(
          file.warning
            ? t("transcription.simple.meetingSavedWithWarning", { warning: file.warning })
            : t("transcription.simple.meetingSaved"),
        );
        return;
      }
      if (file.warning) setMeetingNotice(t("transcription.meeting.warningNotice", { warning: file.warning }));
      await loadFileInfo(file.path);
      await adoptTranscriptionJob(file.jobId);
    },
    [loadFileInfo, t],
  );

  const isRecording = meetingStatus?.recording ?? false;
  const watchingMeeting = isRecording || (meetingStatus?.stopping ?? false);
  useEffect(() => {
    if (!watchingMeeting) return;
    const timer = window.setInterval(() => {
      setClockNow(Date.now());
      refreshMeeting()
        .then((next) => {
          if (next.recording || next.stopping || stoppingHereRef.current) return;
          if (next.lastError) setMeetingError(next.lastError);
          if (next.lastFile) return handleSavedMeeting(next.lastFile);
        })
        .catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [watchingMeeting, refreshMeeting, handleSavedMeeting]);

  const startLiveRec = async () => {
    setMeetingBusy(true);
    setMeetingError("");
    setMeetingNotice("");
    try {
      setMeetingStatus(await cmd<MeetingStatus>(CMD.meetingStart));
      setClockNow(Date.now());
    } catch (error) {
      setMeetingError(String(error));
    } finally {
      setMeetingBusy(false);
    }
  };

  const stopLiveRec = async () => {
    setMeetingBusy(true);
    stoppingHereRef.current = true;
    setMeetingError("");
    setMeetingNotice("");
    try {
      const file = await cmd<MeetingRecordingFile>(CMD.meetingStop);
      setMeetingStatus({
        recording: false,
        startedAtMs: null,
        warning: null,
        stopping: false,
        lastFile: file,
        lastError: null,
      });
      await handleSavedMeeting(file);
    } catch (error) {
      setMeetingError(String(error));
      await refreshMeeting().catch(() => undefined);
    } finally {
      stoppingHereRef.current = false;
      setMeetingBusy(false);
    }
  };

  // 关闭导出弹层
  useEffect(() => {
    if (!exportOpen) return;
    const onDown = (event: PointerEvent) => {
      if (exportMenuRef.current && !exportMenuRef.current.contains(event.target as Node)) {
        setExportOpen(false);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setExportOpen(false);
    };
    document.addEventListener("pointerdown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [exportOpen]);

  // 切换识别任务时重置标星与重命名
  useEffect(() => {
    setStarredIds({});
    setSpeakerNames({});
    setOnlyStarred(false);
    setSearchQuery("");
  }, [jobId]);

  const segments = useMemo(
    () =>
      buildDialogueSegments(result, {
        smartFormat: subtitleFormat.smartFormat,
        localRulesEnabled: subtitleFormat.localRulesEnabled,
        localRules,
        customTerms: currentCustomTerms(),
      }),
    [result, subtitleFormat.smartFormat, subtitleFormat.localRulesEnabled, localRules],
  );

  const speakerKeys = useMemo(() => {
    const keys: string[] = [];
    for (const seg of segments) {
      if (seg.speakerKey && !keys.includes(seg.speakerKey)) keys.push(seg.speakerKey);
    }
    return keys;
  }, [segments]);

  const labelForSpeaker = useCallback(
    (key: string) => speakerNames[key]?.trim() || t("transcription.speakerLabel", { speaker: key }),
    [speakerNames, t],
  );

  // 播放器状态 + Rust 高速波形
  const audioRef = useRef<HTMLAudioElement>(null);
  const mediaSrc = useMemo(
    () => (selectedFile?.path ? convertFileSrc(selectedFile.path) : null),
    [selectedFile?.path],
  );
  const [playing, setPlaying] = useState(false);
  const [currentMs, setCurrentMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [rate, setRate] = useState<number>(1);
  const [muted, setMuted] = useState(false);
  const [waveform, setWaveform] = useState<WaveformColumn[]>([]);
  const [waveformLoading, setWaveformLoading] = useState(false);

  useEffect(() => {
    setPlaying(false);
    setCurrentMs(0);
    setDurationMs(result?.durationMs ?? 0);
  }, [mediaSrc]);

  useEffect(() => {
    if (result?.durationMs && result.durationMs > 0) {
      setDurationMs((prev) => (prev > 0 ? prev : result.durationMs ?? 0));
    }
  }, [result?.durationMs]);

  useEffect(() => {
    if (!selectedFile?.path && !mediaSrc) {
      setWaveform([]);
      setWaveformLoading(false);
      return;
    }
    let disposed = false;
    const controller = new AbortController();
    setWaveformLoading(true);
    void loadAudioWaveform(selectedFile?.path ?? null, mediaSrc, 1200, controller.signal)
      .then((loaded) => {
        if (disposed || !loaded) return;
        setWaveform(loaded.columns);
        if (loaded.durationMs > 0) setDurationMs((cur) => cur || loaded.durationMs);
      })
      .catch(() => {
        if (!disposed) setWaveform([]);
      })
      .finally(() => {
        if (!disposed) setWaveformLoading(false);
      });
    return () => {
      disposed = true;
      controller.abort();
    };
  }, [selectedFile?.path, mediaSrc]);

  useEffect(() => {
    if (audioRef.current) audioRef.current.playbackRate = rate;
  }, [rate]);

  useEffect(() => {
    if (audioRef.current) audioRef.current.muted = muted;
  }, [muted]);

  const totalDurationMs = useMemo(() => {
    const lastSegEnd = segments.length > 0 ? segments[segments.length - 1].endMs : 0;
    return Math.max(durationMs, result?.durationMs ?? 0, lastSegEnd);
  }, [durationMs, result?.durationMs, segments]);

  const seekTo = useCallback(
    (targetMs: number, autoPlay = false) => {
      const clamped = Math.max(0, Math.min(totalDurationMs || targetMs, targetMs));
      setCurrentMs(clamped);
      const audio = audioRef.current;
      if (audio && Number.isFinite(audio.duration)) {
        audio.currentTime = clamped / 1000;
        if (autoPlay && audio.paused) {
          audio.playbackRate = rate;
          void audio.play().catch(() => undefined);
        }
      }
    },
    [totalDurationMs, rate],
  );

  const togglePlay = useCallback(() => {
    const audio = audioRef.current;
    if (!audio || !mediaSrc) return;
    if (audio.paused) {
      audio.playbackRate = rate;
      void audio.play().catch(() => undefined);
    } else {
      audio.pause();
    }
  }, [mediaSrc, rate]);

  const cycleRate = useCallback(() => {
    setRate((cur) => {
      const idx = RATE_OPTIONS.indexOf(cur as (typeof RATE_OPTIONS)[number]);
      return RATE_OPTIONS[(idx + 1) % RATE_OPTIONS.length];
    });
  }, []);

  const activeSegmentId = useMemo(() => {
    if (segments.length === 0) return null;
    for (let i = segments.length - 1; i >= 0; i -= 1) {
      if (currentMs >= segments[i].beginMs - 120) return segments[i].id;
    }
    return segments[0].id;
  }, [segments, currentMs]);

  const starMarkersMs = useMemo(
    () => segments.filter((seg) => starredIds[seg.id]).map((seg) => seg.beginMs),
    [segments, starredIds],
  );

  const filteredSegments = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return segments.filter((seg) => {
      if (onlyStarred && !starredIds[seg.id]) return false;
      if (!q) return true;
      const sp = seg.speakerKey ? labelForSpeaker(seg.speakerKey).toLowerCase() : "";
      return seg.text.toLowerCase().includes(q) || sp.includes(q);
    });
  }, [segments, onlyStarred, starredIds, searchQuery, labelForSpeaker]);

  // AI 纪要
  const [summaryError, setSummaryError] = useState("");
  const mineSummary = summary?.jobId === jobId ? summary : null;
  const summaryRunning = mineSummary?.running ?? false;

  const formatForExport = (format: "md" | "txt") => {
    if (viewTab === "summary" && mineSummary?.text) {
      return mineSummary.text;
    }
    const title = selectedFile?.name?.replace(/\.[^.]+$/, "") || t("transcription.simple.defaultTitle");
    const body = segments
      .map((seg) => {
        const parts: string[] = [];
        if (exportIncludeTime) parts.push(`[${formatShortClock(seg.beginMs)}]`);
        if (exportIncludeSpeaker && seg.speakerKey) parts.push(labelForSpeaker(seg.speakerKey));
        const prefix = parts.length > 0
          ? (format === "md" ? `**${parts.join(" ")}** ` : t("transcription.simple.exportPlainPrefix", { meta: parts.join(" ") }))
          : "";
        return `${prefix}${seg.text}`;
      })
      .join("\n\n");
    return format === "md" ? `# ${title}\n\n${body}\n` : `${body}\n`;
  };

  const handleExportDoc = async (format: "md" | "txt") => {
    setExportOpen(false);
    const content = formatForExport(format);
    if (!content.trim()) return;
    const baseName = selectedFile?.name?.replace(/\.[^.]+$/, "") || t("transcription.simple.defaultTitle");
    const suffix = viewTab === "summary" && mineSummary?.text ? t("transcription.simple.summaryFileSuffix") : "";
    try {
      const target = await save({
        title: format === "md" ? t("transcription.simple.exportMdTitle") : t("transcription.simple.exportTxtTitle"),
        defaultPath: `${baseName}${suffix}.${format}`,
        filters: [
          format === "md"
            ? { name: t("transcription.simple.exportMdFilter"), extensions: ["md"] }
            : { name: t("transcription.simple.exportTxtFilter"), extensions: ["txt"] },
        ],
      });
      if (!target) return;
      await cmd(CMD.saveTextFile, { path: target, content });
      notify(t("transcription.export.doneNotify"));
    } catch (error) {
      notifyError(t("transcription.export.failed", { error: String(error) }));
    }
  };

  const handleCopyDoc = async () => {
    const content = formatForExport("txt");
    if (!content.trim()) return;
    try {
      await navigator.clipboard.writeText(content);
      notify(t("transcription.simple.copiedNotify"));
    } catch {
      notifyError(t("transcription.simple.copyFailedNotify"));
    }
  };

  const triggerSummary = () => {
    if (!jobId || segments.length === 0) return;
    setSummaryError("");
    const textWithSpeakersAndTime = segments
      .map((seg) => {
        const sp = seg.speakerKey ? t("transcription.simple.exportPlainPrefix", { meta: labelForSpeaker(seg.speakerKey) }) : "";
        return `[${formatShortClock(seg.beginMs)}] ${sp}${seg.text}`;
      })
      .join("\n");
    void cmd(CMD.summarizeTranscript, { jobId, text: textWithSpeakersAndTime }).catch((reason: unknown) => {
      setSummaryError(String(reason));
    });
  };

  const renderSummaryTextWithAnchors = (text: string) => {
    const tokenRe = /(\[?\b\d{1,2}:\d{2}(?::\d{2})?\b\]?)/g;
    return text.split("\n").map((line, lineIdx) => (
      <p key={lineIdx} className="select-text text-[13.5px] leading-[1.75] text-[var(--color-fg)]">
        {line.split(tokenRe).map((part, partIdx) => {
          const cleanToken = part.replace(/^\[|\]$/g, "");
          const ms = /^\d{1,2}:\d{2}(?::\d{2})?$/.test(cleanToken) ? parseTimestampTokenMs(cleanToken) : null;
          if (ms === null || !mediaSrc) return <span key={partIdx}>{part}</span>;
          return (
            <button
              key={partIdx}
              type="button"
              onClick={() => seekTo(ms, true)}
              className="mx-0.5 inline-flex cursor-pointer items-center rounded-[var(--radius-xs)] bg-[var(--accent-soft)] px-1.5 py-0.5 font-mono text-[11px] font-medium tabular-nums text-[var(--color-accent-text)] hover:bg-[var(--accent-soft-strong)]"
              title={t("transcription.simple.summaryAnchorTitle")}
            >
              {cleanToken}
            </button>
          );
        })}
      </p>
    ));
  };

  const running = stage === "uploading" || stage === "recognizing";
  const fileIssue = selectedFile ? fileRecognitionIssue(selectedFile, params.model) : null;
  const activeError = errorMessage || fileIssue || fileMessage || meetingError;
  const hasContent = segments.length > 0;
  const starredCount = Object.values(starredIds).filter(Boolean).length;

  const selectInputMode = (next: InputMode) => {
    if (next === inputMode) return;
    setInputDir(next === "liveRec" ? 1 : -1);
    setInputMode(next);
  };

  return (
    <>
      {mediaSrc && (
        <audio
          ref={audioRef}
          src={mediaSrc}
          preload="metadata"
          onLoadedMetadata={(event) => {
            const d = event.currentTarget.duration;
            if (Number.isFinite(d) && d > 0) setDurationMs(Math.round(d * 1000));
          }}
          onTimeUpdate={(event) => setCurrentMs(event.currentTarget.currentTime * 1000)}
          onPlay={() => setPlaying(true)}
          onPause={() => setPlaying(false)}
          onEnded={() => setPlaying(false)}
        />
      )}

      <SimpleSplit
        controls={
          <>
            <div
              role="tablist"
              aria-label={t("transcription.simple.sourceAria")}
              className="grid h-[32px] w-full flex-none grid-cols-2 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
            >
              {INPUT_TABS.map((item) => {
                const isSelected = inputMode === item.key;
                return (
                  <button
                    key={item.key}
                    type="button"
                    role="tab"
                    aria-selected={isSelected}
                    onClick={() => selectInputMode(item.key)}
                    className={cn(
                      "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12px] transition-colors duration-[var(--dur-base)]",
                      "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      isSelected
                        ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-semibold text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                        : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                    )}
                  >
                    {item.icon}
                    <span className="truncate">{t(item.labelKey)}</span>
                  </button>
                );
              })}
            </div>

            <CrossSlide
              activeKey={inputMode}
              direction={inputDir}
              layout="flow"
              surfaceClassName="bg-[var(--color-bg)]"
            >
              {inputMode === "upload" && (
                <div className="flex flex-col gap-[22px]">
                  <div
                    role="button"
                    tabIndex={0}
                    onClick={() => !running && pickState !== "loading" && void pickFile()}
                    onKeyDown={(event) => {
                      if ((event.key === "Enter" || event.key === " ") && !running && pickState !== "loading") {
                        event.preventDefault();
                        void pickFile();
                      }
                    }}
                    className={cn(
                      "cursor-pointer rounded-[var(--radius-md)] border transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      dragActive
                        ? "border-[var(--color-accent)] bg-[var(--accent-soft)]"
                        : selectedFile
                          ? "border-[var(--color-line-strong)] bg-[var(--color-surface)] hover:border-[var(--color-line-hover)]"
                          : "border-dashed border-[var(--color-line-strong)] bg-[var(--color-surface)]/70 hover:border-[var(--color-accent)] hover:bg-[var(--accent-soft)]",
                      selectedFile ? "flex items-center justify-between gap-2.5 px-3.5 py-3" : "flex flex-col items-center gap-1.5 px-4 py-5 text-center",
                    )}
                  >
                    {selectedFile ? (
                      <>
                        <div className="flex min-w-0 items-center gap-2.5">
                          <FileAudio className="h-4 w-4 flex-none text-[var(--color-accent-text)]" strokeWidth={1.75} aria-hidden />
                          <div className="min-w-0">
                            <div className="truncate text-[13px] font-medium text-[var(--color-fg)]">{selectedFile.name}</div>
                            <div className="mt-0.5 text-[11.5px] tabular-nums text-[var(--color-fg-subtle)]">{formatSize(selectedFile.size)}</div>
                          </div>
                        </div>
                        <Button
                          size="sm"
                          disabled={running || pickState === "loading"}
                          onClick={(event) => {
                            event.stopPropagation();
                            void pickFile();
                          }}
                        >
                          {t("transcription.simple.changeFile")}
                        </Button>
                      </>
                    ) : (
                      <>
                        <Download className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                        <div className="text-[13px] font-medium text-[var(--color-fg)]">{t("transcription.simple.dropzoneTitle")}</div>
                        <div className="text-[11.5px] text-[var(--color-fg-subtle)]">{t("transcription.simple.dropzoneSubtitle")}</div>
                      </>
                    )}
                  </div>

                  <Group title={t("transcription.simple.settingsGroup")}>
                    <TranscriptionModelRow />
                    <Row label={t("transcription.meeting.diarizationLabel")} hint={t("transcription.simple.diarizationHint")}>
                      <Switch
                        checked={params.diarizationEnabled}
                        onChange={(diarizationEnabled) => setParams({ diarizationEnabled })}
                        label={t("transcription.meeting.diarizationLabel")}
                      />
                    </Row>
                    <Row label={t("transcription.subtitles.localRulesLabel")} hint={t("transcription.simple.localRulesHint")}>
                      <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                        {t("transcription.action.manage")}
                      </Button>
                      <Switch
                        checked={subtitleFormat.localRulesEnabled}
                        onChange={(localRulesEnabled) => updateSubtitleFormat({ localRulesEnabled })}
                        label={t("transcription.subtitles.localRulesLabel")}
                      />
                    </Row>
                  </Group>
                </div>
              )}

              {inputMode === "liveRec" && (
                <div className="flex flex-col gap-[22px]">
                  <Group title={t("transcription.simple.liveRecGroup")}>
                    <Row
                      label={t("transcription.simple.recordModeLabel")}
                      hint={t("transcription.simple.recordModeHint")}
                    >
                      <span className="text-xs text-[var(--color-fg-muted)]">{t("transcription.simple.recordModeValue")}</span>
                    </Row>
                    <TranscriptionModelRow />
                    <Row label={t("transcription.simple.postRecDiarizationLabel")} hint={t("transcription.simple.postRecDiarizationHint")}>
                      <Switch
                        checked={params.diarizationEnabled}
                        onChange={(diarizationEnabled) => setParams({ diarizationEnabled })}
                        label={t("transcription.simple.postRecDiarizationLabel")}
                      />
                    </Row>
                    <Row label={t("transcription.simple.recordingsFolderLabel")}>
                      <Button
                        size="sm"
                        variant="text"
                        onClick={() => void cmd(CMD.openMeetingRecordings).catch((reason: unknown) => setMeetingError(String(reason)))}
                      >
                        <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                        <span>{t("transcription.simple.openFolderShort")}</span>
                      </Button>
                    </Row>
                  </Group>

                  {(meetingNotice || meetingStatus?.warning) && (
                    <p role="status" className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
                      {meetingNotice || meetingStatus?.warning}
                    </p>
                  )}
                </div>
              )}
            </CrossSlide>
          </>
        }
        footer={
          <>
            {activeError && (
              <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
                {activeError}
              </p>
            )}
            {!hasApiKey && (
              <Button size="sm" onClick={openProviderSettings}>
                {t("transcription.simple.configureAsrKey")}
              </Button>
            )}
            {inputMode === "liveRec" ? (
              isRecording ? (
                <Button
                  variant="danger"
                  disabled={meetingBusy}
                  className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                  onClick={() => void stopLiveRec()}
                >
                  <Square className="h-3.5 w-3.5 fill-current" aria-hidden />
                  <span>{t("transcription.simple.stopAndTranscribe")}</span>
                </Button>
              ) : (
                <Button
                  variant="primary"
                  disabled={meetingBusy || !meetingStatus || meetingStatus.stopping}
                  className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                  onClick={() => void startLiveRec()}
                >
                  <Mic className="h-3.5 w-3.5" strokeWidth={1.9} aria-hidden />
                  <span>{meetingStatus?.stopping ? t("transcription.simple.savingRecording") : t("transcription.simple.startMeetingRec")}</span>
                </Button>
              )
            ) : running ? (
              <Button
                variant="danger"
                className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                onClick={cancelTranscription}
              >
                {t("transcription.simple.cancelTranscribe")}
              </Button>
            ) : (
              <Button
                variant="primary"
                className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                disabled={!selectedFile || Boolean(fileIssue)}
                onClick={startTranscription}
              >
                {t("transcription.simple.startTranscribe")}
              </Button>
            )}
          </>
        }
        stageClassName="p-0 bg-[var(--color-bg)] items-stretch justify-stretch"
        stage={
          <div className="flex h-full min-h-0 w-full flex-col">
            {/* 顶部轻工具栏 */}
            {(hasContent || running) && (
              <div className="flex h-[46px] flex-none items-center justify-between gap-2 border-b border-[var(--color-line)] px-5">
                <div
                  role="tablist"
                  aria-label={t("transcription.simple.viewTabAria")}
                  className="inline-flex h-[30px] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px] text-xs"
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={viewTab === "dialogue"}
                    onClick={() => setViewTab("dialogue")}
                    className={cn(
                      "h-full cursor-pointer rounded-[5px] border px-3 transition-colors duration-[var(--dur-base)]",
                      viewTab === "dialogue"
                        ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-semibold text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                        : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                    )}
                  >
                    {t("transcription.simple.tabDialogue")}
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={viewTab === "summary"}
                    disabled={!hasContent}
                    onClick={() => setViewTab("summary")}
                    className={cn(
                      "inline-flex h-full cursor-pointer items-center gap-1 rounded-[5px] border px-3 transition-colors duration-[var(--dur-base)] disabled:cursor-not-allowed disabled:opacity-45",
                      viewTab === "summary"
                        ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-semibold text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                        : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                    )}
                  >
                    <Sparkles className="h-3 w-3" strokeWidth={1.8} aria-hidden />
                    <span>{t("transcription.simple.tabSummary")}</span>
                  </button>
                </div>

                {hasContent && (
                  <div className="flex items-center gap-1.5">
                    {viewTab === "dialogue" && (
                      <div className="relative flex items-center">
                        <Search className="pointer-events-none absolute left-2.5 h-3.5 w-3.5 text-[var(--color-fg-faint)]" strokeWidth={1.75} aria-hidden />
                        <input
                          type="search"
                          value={searchQuery}
                          onChange={(event) => setSearchQuery(event.target.value)}
                          placeholder={t("transcription.simple.searchPlaceholder")}
                          className="settings-search-input h-[28px] w-[164px] rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] pl-8 pr-2.5 text-xs text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] focus:border-[var(--accent-ring)] focus:outline-none"
                        />
                      </div>
                    )}

                    <Button
                      size="sm"
                      variant="text"
                      aria-label={t("transcription.simple.copyAria")}
                      title={t("transcription.simple.copyFullTitle")}
                      onClick={() => void handleCopyDoc()}
                      className="w-7 px-0"
                    >
                      <Copy className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    </Button>

                    {/* 右上角极简「导出」按钮：点开选格式与时间戳开关 */}
                    <div ref={exportMenuRef} className="relative inline-flex">
                      <Button
                        size="sm"
                        variant="ghost"
                        aria-haspopup="menu"
                        aria-expanded={exportOpen}
                        onClick={() => setExportOpen((v) => !v)}
                      >
                        <Upload className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                        <span>{t("transcription.export.action")}</span>
                      </Button>
                      {exportOpen && (
                        <div
                          role="menu"
                          data-state="open"
                          className="dropdown-menu-panel absolute top-[calc(100%+6px)] right-0 z-[var(--z-popover)] w-48 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1.5 shadow-[var(--shadow-popover)]"
                        >
                          <div className="px-2 py-1 text-[11px] font-medium text-[var(--color-fg-faint)]">
                            {t("transcription.simple.exportFormatHeader")}
                          </div>
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => void handleExportDoc("md")}
                            className="flex w-full cursor-pointer items-center justify-between rounded-[var(--radius-xs)] px-2 py-1.5 text-left text-xs text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]"
                          >
                            <span className="flex items-center gap-2">
                              <FileText className="h-3.5 w-3.5 text-[var(--color-fg-subtle)]" strokeWidth={1.7} aria-hidden />
                              <span>Markdown</span>
                            </span>
                            <span className="font-mono text-[11px] text-[var(--color-fg-faint)]">.md</span>
                          </button>
                          <button
                            type="button"
                            role="menuitem"
                            onClick={() => void handleExportDoc("txt")}
                            className="flex w-full cursor-pointer items-center justify-between rounded-[var(--radius-xs)] px-2 py-1.5 text-left text-xs text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]"
                          >
                            <span className="flex items-center gap-2">
                              <FileText className="h-3.5 w-3.5 text-[var(--color-fg-subtle)]" strokeWidth={1.7} aria-hidden />
                              <span>{t("transcription.simple.exportTxtFilter")}</span>
                            </span>
                            <span className="font-mono text-[11px] text-[var(--color-fg-faint)]">.txt</span>
                          </button>
                          {viewTab === "dialogue" && (
                            <>
                              <div className="my-1.5 h-px bg-[var(--color-line)]" />
                              <div className="px-2 py-1 text-[11px] font-medium text-[var(--color-fg-faint)]">
                                {t("transcription.simple.exportOptionsHeader")}
                              </div>
                              <button
                                type="button"
                                role="menuitemcheckbox"
                                aria-checked={exportIncludeTime}
                                onClick={() => setExportIncludeTime((v) => !v)}
                                className="flex w-full cursor-pointer items-center justify-between rounded-[var(--radius-xs)] px-2 py-1.5 text-xs text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]"
                              >
                                <span>{t("transcription.simple.exportIncludeTime")}</span>
                                {exportIncludeTime && <Check className="h-3.5 w-3.5 text-[var(--color-accent-text)]" strokeWidth={2} aria-hidden />}
                              </button>
                              {speakerKeys.length > 0 && (
                                <button
                                  type="button"
                                  role="menuitemcheckbox"
                                  aria-checked={exportIncludeSpeaker}
                                  onClick={() => setExportIncludeSpeaker((v) => !v)}
                                  className="flex w-full cursor-pointer items-center justify-between rounded-[var(--radius-xs)] px-2 py-1.5 text-xs text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]"
                                >
                                  <span>{t("transcription.simple.exportIncludeSpeaker")}</span>
                                  {exportIncludeSpeaker && <Check className="h-3.5 w-3.5 text-[var(--color-accent-text)]" strokeWidth={2} aria-hidden />}
                                </button>
                              )}
                            </>
                          )}
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* 主体内容区 */}
            <div className="min-h-0 flex-1 overflow-hidden">
              {running ? (
                <div className="flex h-full w-full items-center justify-center px-8">
                  <TimelineWeaveLoader label={statusText || t("transcription.simple.transcribingStatus")} />
                </div>
              ) : hasContent ? (
                <CrossSlide
                  activeKey={viewTab}
                  direction={viewTab === "summary" ? 1 : -1}
                  layout="fill"
                  className="h-full w-full"
                  surfaceClassName="bg-[var(--color-bg)]"
                >
                  {viewTab === "dialogue" ? (
                    <ScrollFade className="h-full w-full" viewportClassName="px-6 py-4 space-y-2.5">
                      {(speakerKeys.length > 0 || starredCount > 0) && (
                        <div className="flex flex-wrap items-center justify-between gap-2 pb-1 text-xs text-[var(--color-fg-subtle)]">
                          <div className="flex flex-wrap items-center gap-1.5">
                            {speakerKeys.length > 0 && <span>{t("transcription.simple.speakersRenameHint")}</span>}
                            {speakerKeys.map((key) => (
                              <button
                                key={key}
                                type="button"
                                onClick={() => {
                                  setRenamingSpeaker(key);
                                  setRenameDraft(labelForSpeaker(key));
                                }}
                                className="inline-flex cursor-pointer items-center gap-1.5 rounded-[var(--radius-xs)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2 py-0.5 text-[11.5px] font-medium text-[var(--color-fg)] hover:border-[var(--color-line-hover)]"
                              >
                                <span
                                  className="h-2 w-2 rounded-full"
                                  style={{ backgroundColor: speakerColor(key, speakerKeys) }}
                                  aria-hidden
                                />
                                <span>{labelForSpeaker(key)}</span>
                              </button>
                            ))}
                          </div>
                          {starredCount > 0 && (
                            <button
                              type="button"
                              onClick={() => setOnlyStarred((v) => !v)}
                              className={cn(
                                "inline-flex cursor-pointer items-center gap-1 rounded-[var(--radius-xs)] border px-2 py-0.5 text-[11.5px] transition-colors",
                                onlyStarred
                                  ? "border-[var(--color-warn)]/40 bg-[var(--color-warn)]/12 font-medium text-[var(--color-warn)]"
                                  : "border-transparent text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)]",
                              )}
                            >
                              <Star className="h-3 w-3 fill-current" aria-hidden />
                              <span>{t("transcription.simple.onlyStarred", { count: starredCount })}</span>
                            </button>
                          )}
                        </div>
                      )}

                      {filteredSegments.length === 0 ? (
                        <div className="py-12 text-center text-xs text-[var(--color-fg-subtle)]">
                          {t("transcription.simple.noMatchingSegments")}
                        </div>
                      ) : (
                        filteredSegments.map((seg) => {
                          const isCurrent = playing && seg.id === activeSegmentId;
                          const isStarred = Boolean(starredIds[seg.id]);
                          return (
                            <div
                              key={seg.id}
                              className={cn(
                                "group rounded-[var(--radius-md)] border px-4 py-3 transition-colors",
                                isCurrent
                                  ? "border-[var(--accent-soft-border)] bg-[var(--accent-soft)]"
                                  : "border-transparent hover:bg-[var(--color-row-hover)]",
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <div className="flex items-center gap-2">
                                  {seg.speakerKey && (
                                    <button
                                      type="button"
                                      onClick={() => {
                                        setRenamingSpeaker(seg.speakerKey);
                                        setRenameDraft(labelForSpeaker(seg.speakerKey!));
                                      }}
                                      className="inline-flex cursor-pointer items-center gap-1.5 text-xs font-semibold text-[var(--color-fg)] hover:text-[var(--color-accent-text)]"
                                    >
                                      <span
                                        className="h-2 w-2 rounded-full"
                                        style={{ backgroundColor: speakerColor(seg.speakerKey, speakerKeys) }}
                                        aria-hidden
                                      />
                                      <span>{labelForSpeaker(seg.speakerKey)}</span>
                                    </button>
                                  )}
                                  {mediaSrc && (
                                    <button
                                      type="button"
                                      onClick={() => seekTo(seg.beginMs, true)}
                                      className="cursor-pointer rounded-[var(--radius-xs)] bg-[var(--color-track)] px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-[var(--color-fg-subtle)] hover:bg-[var(--accent-soft)] hover:text-[var(--color-accent-text)]"
                                      title={t("transcription.simple.playFromHereTitle")}
                                    >
                                      {formatShortClock(seg.beginMs)}
                                    </button>
                                  )}
                                </div>
                                <button
                                  type="button"
                                  aria-label={isStarred ? t("transcription.simple.unstar") : t("transcription.simple.star")}
                                  title={isStarred ? t("transcription.simple.unstar") : t("transcription.simple.star")}
                                  onClick={() =>
                                    setStarredIds((prev) => ({ ...prev, [seg.id]: !prev[seg.id] }))
                                  }
                                  className={cn(
                                    "inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] transition-opacity",
                                    isStarred
                                      ? "text-[var(--color-warn)] opacity-100"
                                      : "text-[var(--color-fg-faint)] opacity-0 group-hover:opacity-100 hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                                  )}
                                >
                                  <Star className={cn("h-3.5 w-3.5", isStarred && "fill-current")} strokeWidth={1.75} aria-hidden />
                                </button>
                              </div>
                              <p
                                onClick={() => {
                                  if (window.getSelection()?.toString()) return;
                                  if (mediaSrc) seekTo(seg.beginMs, true);
                                }}
                                className={cn(
                                  "select-text mt-1.5 whitespace-pre-wrap break-words text-[13.5px] leading-[1.7] text-[var(--color-fg)]",
                                  mediaSrc && "cursor-pointer",
                                )}
                              >
                                {seg.text}
                              </p>
                            </div>
                          );
                        })
                      )}
                    </ScrollFade>
                  ) : (
                    <ScrollFade className="h-full w-full" viewportClassName="flex flex-col px-6 py-5">
                      <div className="mb-4 flex items-center justify-between gap-2">
                        <span className="text-xs text-[var(--color-fg-subtle)]">
                          {t("transcription.simple.summaryHint")}
                        </span>
                        <Button
                          size="sm"
                          variant={mineSummary?.text ? "ghost" : "primary"}
                          disabled={summaryRunning}
                          onClick={triggerSummary}
                        >
                          <Sparkles className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                          <span>
                            {summaryRunning
                              ? t("transcription.simple.generatingSummary")
                              : mineSummary?.text
                                ? t("transcription.summary.regenerate")
                                : t("transcription.simple.generateAiSummary")}
                          </span>
                        </Button>
                      </div>

                      {(summaryError || mineSummary?.error) && (
                        <p role="alert" className="mb-3 text-xs text-[var(--color-err)]">
                          {summaryError || mineSummary?.error}
                        </p>
                      )}

                      {mineSummary?.text ? (
                        <div className="max-w-[680px] space-y-2.5">
                          {renderSummaryTextWithAnchors(mineSummary.text)}
                        </div>
                      ) : !summaryRunning ? (
                        <div className="flex flex-1 flex-col items-center justify-center gap-2.5 text-center">
                          <Sparkles className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                          <p className="text-[13px] text-[var(--color-fg-subtle)]">
                            {t("transcription.simple.summaryEmptyHint")}
                          </p>
                        </div>
                      ) : (
                        <div className="flex flex-1 items-center justify-center">
                          <TimelineWeaveLoader label={t("transcription.simple.summarizingLoader")} />
                        </div>
                      )}
                    </ScrollFade>
                  )}
                </CrossSlide>
              ) : (
                <div className="flex h-full w-full flex-col items-center justify-center gap-2.5 px-8 text-center">
                  <FileAudio className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                  <p className="text-[13px] text-[var(--color-fg-subtle)]">
                    {isRecording
                      ? t("transcription.simple.recordingEmptyState")
                      : t("transcription.simple.idleEmptyState")}
                  </p>
                </div>
              )}
            </div>

            {/* 底部：录制中显示录制条；其余有媒体时显示全站统一波形播放器 */}
            {isRecording ? (
              <div className="flex h-[64px] flex-none items-center justify-between gap-4 border-t border-[var(--color-line)] bg-[var(--color-bg-stage)]/65 px-5">
                <div className="flex items-center gap-2.5">
                  <span className="h-2.5 w-2.5 animate-pulse rounded-full bg-[var(--color-rec)]" aria-hidden />
                  <span role="timer" className="font-mono text-[13px] font-semibold tabular-nums text-[var(--color-fg)]">
                    {formatShortClock(meetingStatus?.startedAtMs ? clockNow - meetingStatus.startedAtMs : 0)}
                  </span>
                  <span className="text-xs text-[var(--color-fg-subtle)]">{t("transcription.simple.recordingBarStatus")}</span>
                </div>
                <Button size="sm" variant="danger" disabled={meetingBusy} onClick={() => void stopLiveRec()}>
                  <Square className="h-3 w-3 fill-current" aria-hidden />
                  <span>{t("transcription.simple.stopAndTranscribeShort")}</span>
                </Button>
              </div>
            ) : mediaSrc ? (
              <AudioTransportBar
                playing={playing}
                currentMs={currentMs}
                durationMs={totalDurationMs}
                rate={rate}
                muted={muted}
                waveform={waveform}
                waveformLoading={waveformLoading}
                markersMs={starMarkersMs}
                onTogglePlay={togglePlay}
                onSeek={(target) => seekTo(target, false)}
                onCycleRate={cycleRate}
                onToggleMute={() => setMuted((v) => !v)}
              />
            ) : null}
          </div>
        }
      />

      <Modal
        open={renamingSpeaker !== null}
        onClose={() => setRenamingSpeaker(null)}
        title={t("transcription.simple.renameModalTitle")}
        className="max-w-sm"
        footer={
          <>
            <Button size="sm" variant="ghost" onClick={() => setRenamingSpeaker(null)}>
              {t("transcription.action.cancel")}
            </Button>
            <Button
              size="sm"
              variant="primary"
              onClick={() => {
                if (renamingSpeaker) {
                  const trimmed = renameDraft.trim();
                  setSpeakerNames((prev) => ({
                    ...prev,
                    [renamingSpeaker]: trimmed || t("transcription.speakerLabel", { speaker: renamingSpeaker }),
                  }));
                }
                setRenamingSpeaker(null);
              }}
            >
              {t("transcription.action.confirm")}
            </Button>
          </>
        }
      >
        <div className="space-y-2.5">
          <p className="text-xs text-[var(--color-fg-subtle)]">
            {t("transcription.simple.renameModalDesc")}
          </p>
          <input
            type="text"
            autoFocus
            value={renameDraft}
            onChange={(event) => setRenameDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !isImeComposing(event) && renamingSpeaker) {
                const trimmed = renameDraft.trim();
                setSpeakerNames((prev) => ({
                  ...prev,
                  [renamingSpeaker]: trimmed || t("transcription.speakerLabel", { speaker: renamingSpeaker }),
                }));
                setRenamingSpeaker(null);
              }
            }}
            placeholder={t("transcription.simple.renamePlaceholder")}
            className="h-[32px] w-full rounded-[var(--radius-sm)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-3 text-[13px] text-[var(--color-fg)] focus:border-[var(--accent-ring)] focus:outline-none"
          />
        </div>
      </Modal>

      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
    </>
  );
}
