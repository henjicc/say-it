import { HelpLabel, Tooltip } from "@/components/ui/Tooltip";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Combine, Plus, Split, Trash2 } from "lucide-react";
import { useT } from "@/i18n";
import { AudioTransportBar } from "@/components/ui/AudioTransportBar";
import { Button } from "@/components/ui/Button";
import { cn } from "@/lib/cn";
import { isMacOS, isWindows, shortcutModifierLabels } from "@/lib/platform";
import {
  findBestSplitOffset,
  formatClock,
  parseClock,
  type EditableCue,
} from "@/features/transcription/subtitles";
import { loadAudioWaveform } from "@/features/transcription/waveformLoader";
import { PlaybackScrubber } from "./subtitle-editor/PlaybackScrubber";
import {
  BASE_PX_PER_SEC,
  MIN_CUE_MS,
  DEFAULT_GAP_MERGE_MS,
  SNAP_DISTANCE_PX,
  MAX_UNDO_HISTORY,
  RATE_OPTIONS,
  TIMELINE_ZOOM_LEVELS,
  WAVEFORM_ZOOM_LEVELS,
  TIMELINE_HEIGHT,
  WAVEFORM_HEIGHT,
  WAVEFORM_TOP,
  CUE_LANE_TOP,
  CUE_LANE_HEIGHT,
  CUE_BLOCK_TOP,
  MAX_WAVEFORM_BUCKETS,
  PLAYHEAD_HARD_SNAP_MS,
  PLAYHEAD_MAX_CORRECTION_RATIO,
} from "./subtitle-editor/constants";
import {
  clamp,
  formatZoom,
  isTypingTarget,
  isInteractiveTarget,
  joinTexts,
  roundCueTimes,
  type DragMode,
  type DragState,
  type PanState,
  type CueNeighbors,
} from "./subtitle-editor/utils";
import { useThemeStore } from "@/store/useThemeStore";
import { ScrollFade } from "@/components/ui/ScrollFade";
import {
  detectAudioPauseRanges,
  drawWaveformCanvas,
  type AudioPauseRange,
  type WaveformColumn,
} from "./subtitle-editor/waveform";
import { CueTextarea } from "./subtitle-editor/CueTextarea";
import { TimeControl } from "./subtitle-editor/TimeControl";

export function SubtitleEditor({
  mediaPath,
  cues,
  onCuesChange,
  footer,
  variant = "full",
  frameless = false,
  headerLeft,
  headerRight,
  emptyMediaNotice,
  undoScopeKey,
  onPausesDetected,
  active = true,
}: {
  mediaPath: string | null;
  cues: EditableCue[];
  onCuesChange: (next: EditableCue[]) => void;
  footer?: React.ReactNode;
  variant?: "full" | "compact";
  frameless?: boolean;
  headerLeft?: React.ReactNode;
  headerRight?: React.ReactNode;
  /** 纯字幕编辑未关联音视频时，替代底部播放器展示的轻提示条。 */
  emptyMediaNotice?: React.ReactNode;
  /** 同一会话内的外部批量更新（如 AI 优化、智能排版）保留并压入 Ctrl+Z 撤销栈；切换文件或重跑识别时改变此键即清空栈。 */
  undoScopeKey?: string;
  onPausesDetected?: (pauses: AudioPauseRange[]) => void;
  /** 视图处于后台隐藏态时为 false，释放全局快捷键拦截并暂停播放。 */
  active?: boolean;
}) {
  const t = useT();
  const compact = variant === "compact";
  const editorRootRef = useRef<HTMLDivElement>(null);
  const audioRef = useRef<HTMLAudioElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const timelineRef = useRef<HTMLDivElement>(null);
  const waveformCanvasRef = useRef<HTMLCanvasElement>(null);
  const dragRef = useRef<DragState | null>(null);
  const panRef = useRef<PanState | null>(null);
  const renderFrameRef = useRef(0);
  const playheadClockRef = useRef<{ displayMs: number; frameAt: number } | null>(null);
  const zoomAnchorRef = useRef<{ timeMs: number; offsetX: number } | null>(null);
  const cueTextRefs = useRef<Record<string, HTMLTextAreaElement | null>>({});
  const historyRef = useRef<{ past: EditableCue[][]; future: EditableCue[][] }>({ past: [], future: [] });
  const expectedCuesRef = useRef<EditableCue[] | null>(null);
  const undoScopeKeyRef = useRef<string | undefined>(undoScopeKey);
  const onPausesDetectedRef = useRef(onPausesDetected);
  onPausesDetectedRef.current = onPausesDetected;
  const textEditSnapshotRef = useRef<EditableCue[] | null>(null);

  const [playing, setPlaying] = useState(false);
  const [currentMs, setCurrentMs] = useState(0);
  const [durationMs, setDurationMs] = useState(0);
  const [rate, setRate] = useState(1);
  const [timelineZoom, setTimelineZoom] = useState(1);
  const [waveformZoom, setWaveformZoom] = useState(1);
  const [selectedCueId, setSelectedCueId] = useState<string | null>(null);
  const [playbackError, setPlaybackError] = useState(false);
  const [waveformColumns, setWaveformColumns] = useState<WaveformColumn[]>([]);
  const [waveformLoading, setWaveformLoading] = useState(false);
  const [gapMergeMs, setGapMergeMs] = useState(DEFAULT_GAP_MERGE_MS);

  const mediaSrc = useMemo(() => (mediaPath ? convertFileSrc(mediaPath) : ""), [mediaPath]);
  const lastEndMs = useMemo(() => cues.reduce((max, cue) => Math.max(max, cue.endMs), 0), [cues]);
  const totalMs = Math.max(durationMs, lastEndMs);
  const playheadRef = useRef<HTMLSpanElement>(null);
  const lastReactSyncAtRef = useRef(0);
  const lastSyncedCueIdRef = useRef<string | null>(null);
  const pxPerSec = BASE_PX_PER_SEC * timelineZoom;
  const pxPerSecRef = useRef(pxPerSec);
  pxPerSecRef.current = pxPerSec;
  const cuesRef = useRef(cues);
  cuesRef.current = cues;
  const timelineWidth = Math.max(320, Math.ceil((totalMs / 1000) * pxPerSec) + 80);
  const playheadLeft = ((playheadClockRef.current?.displayMs ?? currentMs) / 1000) * pxPerSec;
  const lastActiveCueIdxRef = useRef(0);
  const findCueIdAt = (ms: number): string | null => {
    const list = cuesRef.current;
    const prevIdx = lastActiveCueIdxRef.current;
    if (prevIdx >= 0 && prevIdx < list.length) {
      const prevCue = list[prevIdx];
      if (ms >= prevCue.beginMs && ms < prevCue.endMs) {
        if (prevIdx === 0 || list[prevIdx - 1].endMs <= ms) {
          return prevCue.id;
        }
      }
      if (prevIdx + 1 < list.length) {
        const nextCue = list[prevIdx + 1];
        if (ms >= nextCue.beginMs && ms < nextCue.endMs && prevCue.endMs <= ms) {
          lastActiveCueIdxRef.current = prevIdx + 1;
          return nextCue.id;
        }
      }
    }
    const foundIdx = list.findIndex((cue) => ms >= cue.beginMs && ms < cue.endMs);
    if (foundIdx >= 0) {
      lastActiveCueIdxRef.current = foundIdx;
      return list[foundIdx].id;
    }
    return null;
  };
  const activeCueId = useMemo(() => findCueIdAt(currentMs), [cues, currentMs]);
  lastSyncedCueIdRef.current = activeCueId;
  const highlightedCueId = activeCueId ?? selectedCueId;
  const timelineZoomIndex = TIMELINE_ZOOM_LEVELS.indexOf(timelineZoom);
  const waveformZoomIndex = WAVEFORM_ZOOM_LEVELS.indexOf(waveformZoom);
  const secondLabels = useMemo(() => {
    const labels: number[] = [];
    for (let s = 0; s <= Math.ceil(totalMs / 1000); s += 10) labels.push(s);
    return labels;
  }, [totalMs]);

  const stopPlayheadSync = () => {
    playheadClockRef.current = null;
    if (!renderFrameRef.current) return;
    cancelAnimationFrame(renderFrameRef.current);
    renderFrameRef.current = 0;
  };

  /** 播放头不直接镜像 audio.currentTime：Chromium 暂停后再 play() 需要重启音频输出管线，
   * 期间媒体时钟先停滞（约 50~200ms），管线就绪后又带补偿地跳步前进；从 0 首播因管线已预热而无此现象。
   * 直接镜像的观感就是"暂停后再播放，播放头先顿一下再突然跳到前面"，且无法靠改读取时机修复。
   * 因此播放期间用 rAF 壁钟推进播放头，媒体时钟只作为漂移校准源：
   * 小漂移每帧限幅缓慢追平（同时吸收 currentTime 偶发的几毫秒微小回退），
   * 只有超过 PLAYHEAD_HARD_SNAP_MS 的真实跳变（主动 seek 等）才硬对齐。 */
  const syncPlayhead = (frameAt: number) => {
    const audio = audioRef.current;
    if (!audio) return;
    const audioMs = audio.currentTime * 1000;
    const clock = playheadClockRef.current ?? { displayMs: audioMs, frameAt };
    const elapsedMs = Math.max(0, frameAt - clock.frameAt);
    let displayMs = clock.displayMs + elapsedMs * audio.playbackRate;
    const driftMs = audioMs - displayMs;
    if (Math.abs(driftMs) > PLAYHEAD_HARD_SNAP_MS) {
      displayMs = audioMs;
    } else {
      const maxCorrection = elapsedMs * audio.playbackRate * PLAYHEAD_MAX_CORRECTION_RATIO;
      displayMs += clamp(driftMs, -maxCorrection, maxCorrection);
    }
    playheadClockRef.current = { displayMs, frameAt };
    const nextPlayheadLeft = (displayMs / 1000) * pxPerSecRef.current;
    if (playheadRef.current) {
      playheadRef.current.style.left = `${nextPlayheadLeft}px`;
    }
    const container = timelineRef.current;
    if (
      container
      && (nextPlayheadLeft < container.scrollLeft + 48 || nextPlayheadLeft > container.scrollLeft + container.clientWidth - 88)
    ) {
      container.scrollLeft = Math.max(0, nextPlayheadLeft - container.clientWidth / 3);
    }
    const nextCueId = findCueIdAt(displayMs);
    const endedOrPaused = audio.paused || audio.ended;
    if (endedOrPaused || nextCueId !== lastSyncedCueIdRef.current || frameAt - lastReactSyncAtRef.current >= 250) {
      lastReactSyncAtRef.current = frameAt;
      lastSyncedCueIdRef.current = nextCueId;
      setCurrentMs(displayMs);
    }
    if (!endedOrPaused) {
      renderFrameRef.current = requestAnimationFrame(syncPlayhead);
    } else {
      renderFrameRef.current = 0;
    }
  };

  const scrollCueIntoView = (cue: EditableCue, behavior: ScrollBehavior = "smooth") => {
    const container = timelineRef.current;
    if (!container) return;
    const left = (cue.beginMs / 1000) * pxPerSec;
    const right = (cue.endMs / 1000) * pxPerSec;
    if (left >= container.scrollLeft && right <= container.scrollLeft + container.clientWidth) return;
    const targetLeft = Math.max(0, left - container.clientWidth * 0.2);
    container.scrollTo({ left: targetLeft, behavior });
  };

  const seek = (ms: number) => {
    const target = Math.max(0, totalMs > 0 ? Math.min(ms, totalMs) : ms);
    // 主动 seek 后壁钟锚点已失效，置空让下一帧从新的 currentTime 重新起步
    playheadClockRef.current = null;
    setCurrentMs(target);
    const audio = audioRef.current;
    if (audio && !playbackError && Number.isFinite(audio.duration)) {
      audio.currentTime = target / 1000;
    }
  };

  const focusCueEditor = (cueId: string) => {
    setSelectedCueId(cueId);
    const row = listRef.current?.querySelector<HTMLElement>(`[data-cue-id="${cueId}"]`);
    row?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    requestAnimationFrame(() => {
      const input = cueTextRefs.current[cueId];
      if (!input) return;
      input.focus();
      input.select();
    });
  };

  const selectCue = (cue: EditableCue, behavior: ScrollBehavior = "smooth") => {
    setSelectedCueId(cue.id);
    seek(cue.beginMs);
    scrollCueIntoView(cue, behavior);
  };

  const snapThresholdMs = Math.max(40, (SNAP_DISTANCE_PX / pxPerSec) * 1000);
  const snapValue = (value: number, candidates: number[]) => {
    let snapped = value;
    let distance = snapThresholdMs + 1;
    for (const candidate of candidates) {
      const diff = Math.abs(candidate - value);
      if (diff <= snapThresholdMs && diff < distance) {
        snapped = candidate;
        distance = diff;
      }
    }
    return snapped;
  };

  const cueIndexOf = (cueId: string) => cues.findIndex((cue) => cue.id === cueId);

  const cueNeighborsOf = (index: number): CueNeighbors => ({
    prevEnd: index > 0 ? cues[index - 1].endMs : 0,
    nextBegin: index < cues.length - 1 ? cues[index + 1].beginMs : Number.POSITIVE_INFINITY,
  });

  /**
   * 提交一次字幕数组变更；同时记下这是「自己触发的」变更，供下面的 effect 区分外部切换（换文件/切 Tab）。
   *
   * 时间码在这里统一取整：本组件所有写回都经由 applyCues，在唯一收口处理可以一次
   * 覆盖拖动/拉伸/拆分/设为播放头等全部路径，也保证撤销栈里存的都是整数快照。
   * 不取整的话，导出 SRT 会被 Rust 侧的 i64 反序列化拒收（见 roundCueTimes 注释）。
   */
  const applyCues = (next: EditableCue[]) => {
    const rounded = roundCueTimes(next);
    expectedCuesRef.current = rounded;
    onCuesChange(rounded);
  };

  /** 将变更前的快照压入撤销栈，并清空重做栈；用于拖动/文本编辑等连续操作的收尾，以及各类一次性操作。 */
  const pushHistory = (before: EditableCue[] = cues) => {
    const history = historyRef.current;
    history.past.push(before);
    if (history.past.length > MAX_UNDO_HISTORY) history.past.shift();
    history.future = [];
  };

  const undo = () => {
    const history = historyRef.current;
    const previous = history.past.pop();
    if (!previous) return;
    history.future.push(cues);
    applyCues(previous);
  };

  const redo = () => {
    const history = historyRef.current;
    const next = history.future.pop();
    if (!next) return;
    history.past.push(cues);
    applyCues(next);
  };

  const undoRef = useRef(undo);
  undoRef.current = undo;
  const redoRef = useRef(redo);
  redoRef.current = redo;

  const setCueWindow = (index: number, beginMs: number, endMs: number) => {
    applyCues(
      cues.map((cue, cueIndex) => (cueIndex === index ? { ...cue, beginMs, endMs } : cue)),
    );
  };

  const moveCueWindow = (index: number, nextBeginMs: number) => {
    const cue = cues[index];
    if (!cue) return;
    const { prevEnd, nextBegin } = cueNeighborsOf(index);
    const duration = cue.endMs - cue.beginMs;
    const maxBegin = Number.isFinite(nextBegin) ? nextBegin - duration : Number.POSITIVE_INFINITY;
    const clamped = clamp(
      nextBeginMs,
      prevEnd,
      Number.isFinite(maxBegin) ? maxBegin : nextBeginMs,
    );
    const snapped = snapValue(
      clamped,
      [prevEnd, Number.isFinite(nextBegin) ? nextBegin - duration : clamped].filter(Number.isFinite),
    );
    setCueWindow(index, snapped, snapped + duration);
  };

  const resizeCueLeft = (index: number, nextBeginMs: number) => {
    const cue = cues[index];
    if (!cue) return;
    const { prevEnd } = cueNeighborsOf(index);
    const clamped = clamp(nextBeginMs, prevEnd, cue.endMs - MIN_CUE_MS);
    const snapped = snapValue(clamped, [prevEnd]);
    setCueWindow(index, snapped, cue.endMs);
  };

  const resizeCueRight = (index: number, nextEndMs: number) => {
    const cue = cues[index];
    if (!cue) return;
    const { nextBegin } = cueNeighborsOf(index);
    const clamped = clamp(
      nextEndMs,
      cue.beginMs + MIN_CUE_MS,
      Number.isFinite(nextBegin) ? nextBegin : nextEndMs,
    );
    const snapped = snapValue(
      clamped,
      [Number.isFinite(nextBegin) ? nextBegin : clamped].filter(Number.isFinite),
    );
    setCueWindow(index, cue.beginMs, snapped);
  };

  const updateCueText = (cueId: string, patch: Partial<EditableCue>) => {
    applyCues(cues.map((cue) => (cue.id === cueId ? { ...cue, ...patch } : cue)));
  };

  const togglePlay = async () => {
    const audio = audioRef.current;
    if (!audio || playbackError) return;
    if (playing) {
      audio.pause();
      return;
    }
    try {
      audio.playbackRate = rate;
      await audio.play();
    } catch {
      setPlaybackError(true);
    }
  };

  const changeTimelineZoom = (step: -1 | 1, anchorClientX?: number) => {
    const nextIndex = clamp(timelineZoomIndex + step, 0, TIMELINE_ZOOM_LEVELS.length - 1);
    const nextZoom = TIMELINE_ZOOM_LEVELS[nextIndex];
    if (nextZoom === timelineZoom) return;
    const container = timelineRef.current;
    if (container && anchorClientX !== undefined) {
      const rect = container.getBoundingClientRect();
      const offsetX = anchorClientX - rect.left;
      const timeMs = ((container.scrollLeft + offsetX) / pxPerSec) * 1000;
      zoomAnchorRef.current = { timeMs, offsetX };
    }
    setTimelineZoom(nextZoom);
  };

  const changeWaveformZoom = (step: -1 | 1) => {
    const nextIndex = clamp(waveformZoomIndex + step, 0, WAVEFORM_ZOOM_LEVELS.length - 1);
    setWaveformZoom(WAVEFORM_ZOOM_LEVELS[nextIndex]);
  };

  const cycleRate = () => {
    const next = RATE_OPTIONS[(RATE_OPTIONS.indexOf(rate) + 1) % RATE_OPTIONS.length];
    setRate(next);
    if (audioRef.current) audioRef.current.playbackRate = next;
  };

  const deleteCue = (cueId: string) => {
    pushHistory();
    applyCues(cues.filter((cue) => cue.id !== cueId));
    if (selectedCueId === cueId) setSelectedCueId(null);
  };

  const splitCue = (cue: EditableCue) => {
    const index = cueIndexOf(cue.id);
    if (index < 0) return;

    const span = Math.max(0, cue.endMs - cue.beginMs);
    const minSplitMs = cue.beginMs + Math.min(MIN_CUE_MS, Math.floor(span / 2));
    const maxSplitMs = Math.max(minSplitMs, cue.endMs - Math.min(MIN_CUE_MS, Math.floor(span / 2)));

    // 三层拆分优先级：
    // 1. 当前文本框内已有光标位置 → 直接从光标处切分；
    // 2. 播放头落在当前字幕内 → 按播放头时间切分并吸附到最近的中文/英文词边界；
    // 3. 兜底 → 自动选语意/标点最合理的词边界拆分，不腰斩词语。
    const textarea = cueTextRefs.current[cue.id];
    const activeFocused = textarea && document.activeElement === textarea;
    const caretPos = activeFocused ? (textarea.selectionStart ?? -1) : -1;

    let firstText = "";
    let secondText = "";
    let splitMs = Math.round((cue.beginMs + cue.endMs) / 2);

    if (caretPos > 0 && caretPos < cue.text.length) {
      firstText = cue.text.slice(0, caretPos).trim();
      secondText = cue.text.slice(caretPos).trim();
      if (firstText && secondText) {
        const ratio = firstText.length / (firstText.length + secondText.length);
        splitMs = clamp(Math.round(cue.beginMs + span * ratio), minSplitMs, maxSplitMs);
      }
    }

    if (!firstText || !secondText) {
      const inRange = currentMs > cue.beginMs + MIN_CUE_MS && currentMs < cue.endMs - MIN_CUE_MS;
      const targetRatio = inRange && span > 0 ? (currentMs - cue.beginMs) / span : 0.5;
      const trimmed = cue.text.trim();
      const cut = trimmed.length > 1 ? findBestSplitOffset(trimmed, targetRatio) : trimmed.length;
      firstText = trimmed.slice(0, cut).trim();
      secondText = trimmed.slice(cut).trim();
      if (inRange) {
        splitMs = clamp(Math.round(currentMs), minSplitMs, maxSplitMs);
      } else {
        const textRatio = trimmed.length > 0 ? cut / trimmed.length : 0.5;
        splitMs = clamp(Math.round(cue.beginMs + span * textRatio), minSplitMs, maxSplitMs);
      }
    }

    const first: EditableCue = { ...cue, endMs: splitMs, text: firstText };
    const second: EditableCue = {
      ...cue,
      id: `${cue.id}-s${Date.now().toString(36)}`,
      beginMs: splitMs,
      text: secondText,
      badge: undefined,
    };
    pushHistory();
    applyCues([
      ...cues.slice(0, index),
      first,
      second,
      ...cues.slice(index + 1),
    ]);
    setSelectedCueId(second.id);
  };

  const mergeWithNext = (cue: EditableCue) => {
    const index = cueIndexOf(cue.id);
    const next = cues[index + 1];
    if (index < 0 || !next) return;
    const merged: EditableCue = {
      ...cue,
      endMs: Math.max(cue.endMs, next.endMs),
      text: joinTexts(cue.text, next.text),
    };
    pushHistory();
    applyCues([...cues.slice(0, index), merged, ...cues.slice(index + 2)]);
    setSelectedCueId(merged.id);
  };

  const mergeGaps = () => {
    const threshold = Math.max(0, gapMergeMs);
    let changed = false;
    const next = cues.map((cue, index) => {
      const nextCue = cues[index + 1];
      if (nextCue) {
        const gap = nextCue.beginMs - cue.endMs;
        if (gap > 0 && gap < threshold) {
          changed = true;
          return { ...cue, endMs: nextCue.beginMs };
        }
      }
      return cue;
    });
    if (changed) {
      pushHistory();
      applyCues(next);
    }
  };

  const insertAfter = (cue: EditableCue) => {
    const index = cueIndexOf(cue.id);
    if (index < 0) return;
    const next = cues[index + 1];
    const beginMs = cue.endMs;
    const endMs = next
      ? Math.max(beginMs + MIN_CUE_MS, Math.min(next.beginMs, beginMs + 2000))
      : beginMs + 2000;
    const inserted: EditableCue = {
      id: `${cue.id}-i${Date.now().toString(36)}`,
      beginMs,
      endMs,
      text: "",
    };
    pushHistory();
    applyCues([...cues.slice(0, index + 1), inserted, ...cues.slice(index + 1)]);
    setSelectedCueId(inserted.id);
    requestAnimationFrame(() => focusCueEditor(inserted.id));
  };

  const onCuePointerDown = (
    event: React.PointerEvent,
    cue: EditableCue,
    mode: DragMode,
  ) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    dragRef.current = {
      id: cue.id,
      mode,
      startX: event.clientX,
      beginMs: cue.beginMs,
      endMs: cue.endMs,
      beforeCues: cues,
    };
    setSelectedCueId(cue.id);
  };

  const onTimelinePointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    const container = timelineRef.current;
    if (!container) return;
    if (event.button === 1) {
      event.preventDefault();
      event.stopPropagation();
      (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
      panRef.current = { startX: event.clientX, startScrollLeft: container.scrollLeft };
      return;
    }
    if (event.button !== 0) return;
    const rect = container.getBoundingClientRect();
    const x = event.clientX - rect.left + container.scrollLeft;
    seek((x / pxPerSec) * 1000);
  };

  const onTimelinePointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const pan = panRef.current;
    if (pan && timelineRef.current) {
      const nextScrollLeft = pan.startScrollLeft - (event.clientX - pan.startX);
      timelineRef.current.scrollLeft = Math.max(0, nextScrollLeft);
      return;
    }

    const drag = dragRef.current;
    if (!drag) return;
    const index = cueIndexOf(drag.id);
    if (index < 0) return;
    const deltaMs = ((event.clientX - drag.startX) / pxPerSec) * 1000;
    if (drag.mode === "move") {
      moveCueWindow(index, drag.beginMs + deltaMs);
    } else if (drag.mode === "left") {
      resizeCueLeft(index, drag.beginMs + deltaMs);
    } else {
      resizeCueRight(index, drag.endMs + deltaMs);
    }
  };

  const onTimelinePointerUp = () => {
    const drag = dragRef.current;
    if (drag && drag.beforeCues !== cues) pushHistory(drag.beforeCues);
    dragRef.current = null;
    panRef.current = null;
  };

  /** Ctrl/Alt+滚轮缩放时间轴/波形；挂在编辑面板根节点上，面板内任意位置滚动都能触发，无需精确悬停在时间轴条上。
   * React 的 onWheel 在原生层以 passive 方式注册，其中调用 preventDefault 不会真正拦下浏览器的默认滚动，
   * 因此改用下方 effect 里的原生 addEventListener + { passive: false } 来阻止误触发的页面/列表滚动。 */
  const onEditorWheelRef = useRef<(event: WheelEvent) => void>(() => {});
  onEditorWheelRef.current = (event: WheelEvent) => {
    if (event.ctrlKey) {
      event.preventDefault();
      changeTimelineZoom(event.deltaY < 0 ? 1 : -1, event.clientX);
      return;
    }
    if (event.altKey) {
      event.preventDefault();
      changeWaveformZoom(event.deltaY < 0 ? 1 : -1);
      return;
    }
    const timeline = timelineRef.current;
    if (timeline && event.target instanceof Node && timeline.contains(event.target)) {
      const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      if (delta !== 0) {
        event.preventDefault();
        timeline.scrollLeft += delta;
      }
    }
  };

  useEffect(() => {
    const node = editorRootRef.current;
    if (!node) return;
    const handleWheel = (event: WheelEvent) => onEditorWheelRef.current(event);
    node.addEventListener("wheel", handleWheel, { passive: false });
    return () => node.removeEventListener("wheel", handleWheel);
  }, []);

  /** WebView2/Chromium 对单独按下 Alt 键有默认的"进入系统菜单/加速键"处理，会打乱之后鼠标滚轮的
   * 默认滚动判定，表现为 Alt+滚轮缩放一次之后，页面/列表滚轮整体失灵，要点一下别处才恢复。
   * 阻止 Alt 键 keydown 的默认动作即可避免触发该系统行为，不影响 wheel 事件里正常读取 altKey。 */
  useEffect(() => {
    if (!isWindows || !active) return;
    const onAltKeydown = (event: KeyboardEvent) => {
      if (event.key === "Alt") event.preventDefault();
    };
    window.addEventListener("keydown", onAltKeydown, true);
    return () => window.removeEventListener("keydown", onAltKeydown, true);
  }, [active]);

  useEffect(() => {
    if (active) return;
    const audio = audioRef.current;
    if (audio && !audio.paused) audio.pause();
    stopPlayheadSync();
    setPlaying(false);
  }, [active]);

  useEffect(() => {
    stopPlayheadSync();
    setPlaying(false);
    setCurrentMs(0);
    setDurationMs(0);
    setPlaybackError(false);
    setWaveformColumns([]);
    setWaveformLoading(false);
    setSelectedCueId(null);
  }, [mediaSrc]);

  /** cues 由外部替换时区分两种场景：
   * - 内部编辑（`cues === expectedCuesRef.current`）：直接放行，保留由 `pushHistory()` 维护的撤销栈；
   * - 会话键切换（换文件、切对齐 Tab、重新识别）或未传 `undoScopeKey` 的外部替换：清空历史栈；
   * - 同一 `undoScopeKey` 下的外部批量替换（如 AI 优化、切换智能排版）：将旧快照压入撤销栈，支持 Ctrl+Z 一键回退。 */
  useEffect(() => {
    if (undoScopeKey !== undefined && undoScopeKey !== undoScopeKeyRef.current) {
      undoScopeKeyRef.current = undoScopeKey;
      historyRef.current = { past: [], future: [] };
      expectedCuesRef.current = cues;
      return;
    }
    undoScopeKeyRef.current = undoScopeKey;
    if (cues === expectedCuesRef.current) return;
    if (undoScopeKey === undefined) {
      historyRef.current = { past: [], future: [] };
    } else if (expectedCuesRef.current && expectedCuesRef.current.length > 0) {
      const history = historyRef.current;
      history.past.push(expectedCuesRef.current);
      if (history.past.length > MAX_UNDO_HISTORY) history.past.shift();
      history.future = [];
    }
    expectedCuesRef.current = cues;
  }, [cues, undoScopeKey]);

  useEffect(() => {
    if (!mediaPath && !mediaSrc) {
      setWaveformColumns([]);
      onPausesDetectedRef.current?.([]);
      setWaveformLoading(false);
      return;
    }
    let disposed = false;
    const controller = new AbortController();
    const loadWaveform = async () => {
      setWaveformLoading(true);
      try {
        const loaded = await loadAudioWaveform(
          mediaPath,
          mediaSrc,
          MAX_WAVEFORM_BUCKETS,
          controller.signal,
        );
        if (disposed || !loaded) return;
        setWaveformColumns(loaded.columns);
        if (loaded.durationMs > 0) {
          setDurationMs((current) => current || loaded.durationMs);
          onPausesDetectedRef.current?.(detectAudioPauseRanges(loaded.columns, loaded.durationMs));
        }
      } catch {
        if (!disposed) {
          setWaveformColumns([]);
          onPausesDetectedRef.current?.([]);
        }
      } finally {
        if (!disposed) setWaveformLoading(false);
      }
    };
    void loadWaveform();
    return () => {
      disposed = true;
      controller.abort();
    };
  }, [mediaPath, mediaSrc]);

  useEffect(() => () => stopPlayheadSync(), []);

  const [muted, setMuted] = useState(false);

  useEffect(() => {
    if (audioRef.current) audioRef.current.playbackRate = rate;
  }, [rate]);

  useEffect(() => {
    if (audioRef.current) audioRef.current.muted = muted;
  }, [muted]);

  // 画布颜色读自主题令牌，切换主题或系统深浅色后也要重绘。
  const theme = useThemeStore((s) => s.theme);
  const systemTone = useThemeStore((s) => s.systemTone);
  // 画布只覆盖时间轴的可视窗口，跟随横向滚动平移重绘。详见 waveform.ts 的说明：
  // 跟随整条时间轴会在十几分钟的音频上触及浏览器画布上限，整块波形静默变空白。
  const redrawWaveform = useCallback(() => {
    const container = timelineRef.current;
    const canvas = waveformCanvasRef.current;
    if (!container || !canvas) return;
    drawWaveformCanvas(
      canvas,
      waveformColumns,
      container.clientWidth,
      WAVEFORM_HEIGHT,
      waveformZoom,
      container.scrollLeft,
      timelineWidth,
    );
  }, [theme, systemTone, timelineWidth, waveformColumns, waveformZoom]);

  useEffect(() => {
    redrawWaveform();
  }, [redrawWaveform]);

  useEffect(() => {
    const container = timelineRef.current;
    if (!container) return;
    let frame = 0;
    const schedule = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        redrawWaveform();
      });
    };
    container.addEventListener("scroll", schedule, { passive: true });
    const observer = new ResizeObserver(schedule);
    observer.observe(container);
    return () => {
      container.removeEventListener("scroll", schedule);
      observer.disconnect();
      if (frame) cancelAnimationFrame(frame);
    };
  }, [redrawWaveform]);

  useEffect(() => {
    const anchor = zoomAnchorRef.current;
    if (!anchor || !timelineRef.current) return;
    timelineRef.current.scrollLeft = Math.max(
      0,
      (anchor.timeMs / 1000) * pxPerSec - anchor.offsetX,
    );
    zoomAnchorRef.current = null;
  }, [pxPerSec]);

  useEffect(() => {
    if (!active) return;
    const onWindowKeydown = (event: KeyboardEvent) => {
      if (event.code !== "Space" || event.repeat || event.ctrlKey || event.altKey || event.metaKey) return;
      if (isTypingTarget(event.target)) return;
      if (!mediaSrc || playbackError) return;
      event.preventDefault();
      void togglePlay();
    };
    window.addEventListener("keydown", onWindowKeydown, true);
    return () => window.removeEventListener("keydown", onWindowKeydown, true);
  }, [active, mediaSrc, playbackError, playing, rate]);

  useEffect(() => {
    if (!active) return;
    const onUndoRedoKeydown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      // 与上面的空格键处理一致：输入框里的撤销/重做交还给浏览器原生行为。
      // 这个监听挂在 window 上且是捕获阶段，不加这道守卫的话，只要本编辑器处于
      // 挂载状态，主窗口里任何 input/textarea 的原生撤销都会被吃掉并错误地
      // 改为撤销字幕改动（例如文稿对齐页上方的文稿框）。
      if (isTypingTarget(event.target)) return;
      const key = event.key.toLowerCase();
      if (key === "z" && !event.shiftKey) {
        event.preventDefault();
        undoRef.current();
      } else if (key === "y" || (key === "z" && event.shiftKey)) {
        event.preventDefault();
        redoRef.current();
      }
    };
    window.addEventListener("keydown", onUndoRedoKeydown, true);
    return () => window.removeEventListener("keydown", onUndoRedoKeydown, true);
  }, [active]);

  useEffect(() => {
    if (!playing || !activeCueId) return;
    listRef.current
      ?.querySelector(`[data-cue-id="${activeCueId}"]`)
      ?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [playing, activeCueId]);

  useEffect(() => {
    if (!playing || !timelineRef.current) return;
    const container = timelineRef.current;
    if (playheadLeft < container.scrollLeft + 48 || playheadLeft > container.scrollLeft + container.clientWidth - 88) {
      // 播放期间该 effect 会随播放头每帧变化重复触发；用 "smooth" 会在这个高频调用下
      // 反复打断、重启浏览器原生的滚动缓动动画，表现为播放头突然"跳"一下。
      // 改为瞬时跳转后，连续高频的小步纠正在视觉上本身就是连贯的，不需要额外动画。
      container.scrollLeft = Math.max(0, playheadLeft - container.clientWidth / 3);
    }
  }, [playing, playheadLeft]);

  const rowIconButton =
    "flex h-7 w-7 items-center justify-center rounded-[var(--radius-sm)] border border-transparent text-[var(--color-fg-subtle)] " +
    "transition-colors duration-[var(--dur-fast)] hover:border-[var(--color-line)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] " +
    "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] disabled:cursor-not-allowed disabled:opacity-35";

  return (
    <div
      ref={editorRootRef}
      className={cn(
        "flex flex-col overflow-hidden",
        frameless
          ? "h-full min-h-0 flex-1 bg-transparent"
          : "rounded-[var(--radius-lg)] border border-[var(--color-line)] bg-[var(--color-surface)]",
      )}
    >
      {mediaSrc && (
        <audio
          ref={audioRef}
          src={mediaSrc}
          preload="metadata"
          onLoadedMetadata={(event) => {
            const duration = event.currentTarget.duration;
            if (Number.isFinite(duration)) setDurationMs(Math.round(duration * 1000));
          }}
          onTimeUpdate={(event) => {
            if (!playing) setCurrentMs(event.currentTarget.currentTime * 1000);
          }}
          onPlay={() => {
            setPlaying(true);
            stopPlayheadSync();
            renderFrameRef.current = requestAnimationFrame(syncPlayhead);
          }}
          onPause={(event) => {
            stopPlayheadSync();
            setPlaying(false);
            setCurrentMs(event.currentTarget.currentTime * 1000);
          }}
          onEnded={(event) => {
            stopPlayheadSync();
            setPlaying(false);
            setCurrentMs(event.currentTarget.currentTime * 1000);
          }}
          onError={() => setPlaybackError(true)}
        />
      )}

      {compact ? (
        <div className="flex min-h-[46px] flex-wrap items-center justify-between gap-2.5 border-b border-[var(--color-line)] px-5 py-2">
          <div className="flex items-center gap-2.5">
            {headerLeft ?? (
              <span className="text-xs font-medium text-[var(--color-fg-muted)]">{t("transcription.editor.workbenchTitle")}</span>
            )}
            <span className="rounded-[var(--radius-xs)] bg-[var(--color-track)] px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-[var(--color-fg-subtle)]">
              {t("transcription.editor.cueCountShort", { count: cues.length })}
            </span>
          </div>
          {headerRight && <div className="flex items-center gap-1.5">{headerRight}</div>}
        </div>
      ) : (
        <div className="flex flex-wrap items-center gap-3 border-b border-[var(--color-line)] px-4 py-3">
          {headerLeft}
          <Tooltip content={t("transcription.editor.playSpaceHint")}><Button size="sm" variant="primary" onClick={togglePlay} disabled={!mediaSrc || playbackError} className="w-16">
            {playing ? t("transcription.editor.pause") : t("transcription.editor.play")}
          </Button></Tooltip>
          <Button size="sm" variant="text" onClick={() => seek(currentMs - 5000)} disabled={!mediaSrc || playbackError} title={t("transcription.editor.seekBack5s")}>
            −5s
          </Button>
          <Button size="sm" variant="text" onClick={() => seek(currentMs + 5000)} disabled={!mediaSrc || playbackError} title={t("transcription.editor.seekForward5s")}>
            +5s
          </Button>
          <Button size="sm" variant="text" onClick={cycleRate} disabled={!mediaSrc || playbackError} title={t("transcription.editor.playbackSpeed")} className="w-12 font-mono tabular-nums">
            {rate}×
          </Button>
          <span className="inline-flex items-center gap-1 rounded-[var(--radius-pill)] border border-[var(--color-line)] px-2 py-1 font-mono text-[11px] text-[var(--color-fg-subtle)]">
            <HelpLabel
              content={t("transcription.editor.timelineZoomHelp", {
                modifier: shortcutModifierLabels.ctrl,
                undoRedo: isMacOS ? t("transcription.editor.undoRedoMac") : t("transcription.editor.undoRedoWin"),
              })}
            >
              {t("transcription.editor.timelineZoomLabel", { zoom: formatZoom(timelineZoom) })}
            </HelpLabel>
          </span>
          <span className="inline-flex items-center gap-1 rounded-[var(--radius-pill)] border border-[var(--color-line)] px-2 py-1 font-mono text-[11px] text-[var(--color-fg-subtle)]">
            <HelpLabel content={t("transcription.editor.waveformZoomHelp", { modifier: shortcutModifierLabels.alt })}>
              {t("transcription.editor.waveformZoomLabel", { zoom: formatZoom(waveformZoom) })}
            </HelpLabel>
          </span>
          <Tooltip content={t("transcription.editor.mergeGapsHint")}><span
            className="inline-flex items-center gap-1.5 rounded-[var(--radius-pill)] border border-[var(--color-line)] px-2 py-1"
          >
            <span className="text-[11px] text-[var(--color-fg-subtle)]">{t("transcription.editor.gapThresholdLabel")}</span>
            <input
              type="number"
              min={0}
              step={10}
              value={gapMergeMs}
              onChange={(event) => setGapMergeMs(Math.max(0, Number(event.target.value) || 0))}
              className="h-6 w-14 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] text-center font-mono text-[11px] tabular-nums text-[var(--color-fg-muted)] focus:outline-none focus:border-[var(--accent-ring)]"
            />
            <span className="text-[11px] text-[var(--color-fg-subtle)]">ms</span>
          </span></Tooltip>
          <Button size="sm" onClick={mergeGaps} disabled={cues.length < 2}>
            {t("transcription.editor.mergeGapsAction")}
          </Button>
          <span className="font-mono text-xs tabular-nums text-[var(--color-fg-subtle)]">
            {formatClock(currentMs)} / {formatClock(totalMs)}
          </span>
          <PlaybackScrubber
            value={currentMs}
            max={totalMs}
            disabled={totalMs === 0}
            onSeek={seek}
            ariaValueText={`${formatClock(currentMs)} / ${formatClock(totalMs)}`}
            className="min-w-40 flex-1"
          />
          {headerRight && <div className="flex items-center gap-1.5">{headerRight}</div>}
        </div>
      )}

      {playbackError && (
        <p className="border-b border-[var(--color-line)] bg-[color-mix(in_srgb,var(--color-warn)_8%,transparent)] px-4 py-2 text-xs text-[var(--color-warn)]">
          {t("transcription.editor.playbackUnsupported")}
        </p>
      )}

      <div
        ref={timelineRef}
        className={cn(
          "relative flex-none overflow-x-auto border-b border-[var(--color-line)]",
          frameless ? "bg-transparent" : "bg-[var(--color-bg)]",
        )}
        onPointerDown={onTimelinePointerDown}
        onPointerMove={onTimelinePointerMove}
        onPointerUp={onTimelinePointerUp}
        onPointerCancel={onTimelinePointerUp}
      >
        <div className="relative select-none" style={{ width: `${timelineWidth}px`, height: `${TIMELINE_HEIGHT}px` }}>
          <div
            className="absolute inset-x-0 top-0 h-5 border-b border-[var(--color-line)]"
          >
            <svg
              className="pointer-events-none absolute inset-0 h-full w-full text-[var(--color-line)]"
              aria-hidden="true"
            >
              <defs>
                <pattern id="timeline-second-ticks" width={pxPerSec} height="20" patternUnits="userSpaceOnUse">
                  <path d="M 0.5 0 V 20" stroke="currentColor" strokeWidth="1" />
                </pattern>
              </defs>
              <rect width="100%" height="100%" fill="url(#timeline-second-ticks)" />
            </svg>
            {secondLabels.map((s) => (
              <span
                key={s}
                className="absolute top-0.5 font-mono text-[10px] tabular-nums text-[var(--color-fg-subtle)]"
                style={{ left: `${s * pxPerSec + 3}px` }}
              >
                {formatClock(s * 1000).replace(/\.\d+$/, "")}
              </span>
            ))}
          </div>

          <div
            className={cn(
              "absolute inset-x-0 overflow-hidden",
              !frameless && "rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-bg-sidebar)]",
            )}
            style={{ top: `${WAVEFORM_TOP}px`, height: `${WAVEFORM_HEIGHT}px` }}
          >
            {waveformColumns.length > 0 ? (
              <canvas
                ref={waveformCanvasRef}
                className="absolute left-0 top-0 block"
                style={{ height: `${WAVEFORM_HEIGHT}px` }}
              />
            ) : (
              <div className="flex h-full items-center justify-center text-[11px] text-[var(--color-fg-subtle)]">
                {waveformLoading ? t("transcription.editor.generatingWaveform") : ""}
              </div>
            )}
          </div>

          <div
            className={cn(
              "absolute inset-x-0",
              !frameless && "rounded-[var(--radius-md)] border border-[color-mix(in_srgb,var(--color-line)_78%,transparent)] bg-[color-mix(in_srgb,var(--color-bg-sidebar)_75%,transparent)]",
            )}
            style={{ top: `${CUE_LANE_TOP}px`, height: `${CUE_LANE_HEIGHT}px` }}
          />

          {cues.map((cue) => {
            const left = (cue.beginMs / 1000) * pxPerSec;
            const width = Math.max(10, ((cue.endMs - cue.beginMs) / 1000) * pxPerSec);
            const isHighlighted = cue.id === highlightedCueId;
            return (
              <div
                key={cue.id}
                className={cn(
                  "absolute flex h-7 cursor-grab items-center overflow-hidden rounded-[var(--radius-sm)] border px-1.5 active:cursor-grabbing",
                  !frameless && "shadow-[0_10px_24px_rgba(0,0,0,0.2)]",
                  isHighlighted
                    ? "border-[var(--color-accent)] bg-[var(--accent-soft-strong)]"
                    : "border-[var(--color-line-strong)] bg-[color-mix(in_srgb,var(--color-surface-strong)_92%,transparent)] hover:border-[var(--accent-ring)]",
                )}
                style={{ top: `${CUE_BLOCK_TOP}px`, left: `${left}px`, width: `${width}px` }}
                title={cue.text}
                onClick={(event) => {
                  event.stopPropagation();
                  selectCue(cue);
                }}
                onDoubleClick={(event) => {
                  event.stopPropagation();
                  selectCue(cue);
                  focusCueEditor(cue.id);
                }}
                onPointerDown={(event) => onCuePointerDown(event, cue, "move")}
              >
                <span className="pointer-events-none truncate text-[11px] leading-none text-[var(--color-fg-muted)]">
                  {cue.text || t("transcription.editor.emptyCueShort")}
                </span>
                <span
                  className="absolute inset-y-0 left-0 w-2 cursor-ew-resize bg-transparent hover:bg-[var(--accent-ring)]"
                  onPointerDown={(event) => onCuePointerDown(event, cue, "left")}
                />
                <span
                  className="absolute inset-y-0 right-0 w-2 cursor-ew-resize bg-transparent hover:bg-[var(--accent-ring)]"
                  onPointerDown={(event) => onCuePointerDown(event, cue, "right")}
                />
              </div>
            );
          })}

          <span
            ref={playheadRef}
            className="pointer-events-none absolute inset-y-0 w-px bg-[var(--color-accent)]"
            style={{
              left: `${playheadLeft}px`,
              boxShadow: "0 0 18px color-mix(in srgb, var(--color-accent) 70%, transparent)",
            }}
            aria-hidden
          />
        </div>
      </div>

      <ScrollFade viewportRef={listRef} className={frameless ? "flex-1" : "max-h-[30rem]"}>
        {cues.length === 0 && <p className="px-4 py-6 text-sm text-[var(--color-fg-subtle)]">{t("transcription.editor.noCues")}</p>}
        {cues.map((cue, index) => {
          const cueIndex = index;
          const isHighlighted = cue.id === highlightedCueId;
          if (compact) {
            return (
              <div
                key={cue.id}
                data-cue-id={cue.id}
                className={cn(
                  "group flex items-start gap-2.5 border-b border-[var(--color-line-soft)] px-5 py-2 transition-colors duration-[var(--dur-fast)] last:border-b-0",
                  isHighlighted ? "bg-[var(--accent-soft)]" : "hover:bg-[var(--color-row-hover)]",
                )}
                onClick={(event) => {
                  if (isInteractiveTarget(event.target)) return;
                  selectCue(cue);
                }}
              >
                <button
                  type="button"
                  title={t("transcription.editor.jumpRangeTitle", { start: formatClock(cue.beginMs), end: formatClock(cue.endMs) })}
                  onClick={(event) => {
                    event.stopPropagation();
                    selectCue(cue);
                  }}
                  className={cn(
                    "mt-[5px] inline-flex h-[22px] flex-none cursor-pointer items-center rounded-[var(--radius-xs)] px-2 font-mono text-[11px] leading-none tabular-nums transition-colors",
                    isHighlighted
                      ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                      : "bg-[var(--color-track)] text-[var(--color-fg-subtle)] hover:text-[var(--color-fg)]",
                  )}
                >
                  {formatClock(cue.beginMs).replace(/\.\d+$/, "")} – {formatClock(cue.endMs).replace(/\.\d+$/, "")}
                </button>
                <div className="min-w-0 flex-1">
                  <CueTextarea
                    value={cue.text}
                    onChange={(text) => updateCueText(cue.id, { text })}
                    onFocus={() => {
                      textEditSnapshotRef.current = cues;
                    }}
                    onBlur={() => {
                      const before = textEditSnapshotRef.current;
                      textEditSnapshotRef.current = null;
                      if (before && before !== cues) pushHistory(before);
                    }}
                    textareaRef={(node) => {
                      cueTextRefs.current[cue.id] = node;
                    }}
                  />
                </div>
                {cue.badge && (
                  <span
                    title={cue.badge.title}
                    className={cn(
                      "mt-[6px] flex-none rounded-[var(--radius-pill)] px-1.5 py-0.5 text-[10.5px] leading-none",
                      cue.badge.tone === "warn"
                        ? "bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] text-[var(--color-warn)]"
                        : "bg-[var(--accent-soft-strong)] text-[var(--color-accent-text)]",
                    )}
                  >
                    {cue.badge.label}
                  </span>
                )}
                <span className="mt-[2px] flex flex-none items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
                  <button
                    type="button"
                    title={t("transcription.editor.splitCueTitle")}
                    className={rowIconButton}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={(event) => { event.stopPropagation(); splitCue(cue); }}
                  >
                    <Split className="h-3.5 w-3.5" strokeWidth={1.6} aria-hidden />
                  </button>
                  <button
                    type="button"
                    title={t("transcription.editor.mergeNextTitle")}
                    className={rowIconButton}
                    disabled={index === cues.length - 1}
                    onClick={(event) => { event.stopPropagation(); mergeWithNext(cue); }}
                  >
                    <Combine className="h-3.5 w-3.5" strokeWidth={1.6} aria-hidden />
                  </button>
                  <button
                    type="button"
                    title={t("transcription.editor.deleteShort")}
                    className={cn(rowIconButton, "hover:text-[var(--color-err)]")}
                    onClick={(event) => { event.stopPropagation(); deleteCue(cue.id); }}
                  >
                    <Trash2 className="h-3.5 w-3.5" strokeWidth={1.6} aria-hidden />
                  </button>
                </span>
              </div>
            );
          }
          return (
            <div
              key={cue.id}
              data-cue-id={cue.id}
              className={cn(
                "border-b border-[var(--color-line)] px-4 py-2.5 transition-colors duration-[var(--dur-fast)] last:border-b-0",
                isHighlighted && "bg-[var(--accent-soft)]",
              )}
              onClick={(event) => {
                if (isInteractiveTarget(event.target)) return;
                selectCue(cue);
              }}
              onDoubleClick={(event) => {
                if (isInteractiveTarget(event.target)) return;
                selectCue(cue);
                focusCueEditor(cue.id);
              }}
            >
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5">
                <button
                  type="button"
                  title={t("transcription.editor.jumpStartTitle")}
                  onClick={(event) => {
                    event.stopPropagation();
                    selectCue(cue);
                  }}
                  className={cn(
                    "flex h-7 min-w-7 items-center justify-center rounded-[var(--radius-sm)] px-1 font-mono text-xs tabular-nums",
                    "transition-colors duration-[var(--dur-fast)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                    isHighlighted
                      ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                      : "text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
                  )}
                >
                  {index + 1}
                </button>
                {cue.badge && (
                  <span
                    title={cue.badge.title}
                    className={cn(
                      "rounded-[var(--radius-pill)] px-1.5 py-0.5 text-[10px] leading-none",
                      cue.badge.tone === "warn"
                        ? "bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] text-[var(--color-warn)]"
                        : "bg-[var(--accent-soft-strong)] text-[var(--color-accent-text)]",
                    )}
                  >
                    {cue.badge.label}
                  </span>
                )}
                <TimeControl
                  label={t("transcription.editor.timeStart")}
                  valueMs={cue.beginMs}
                  onCommit={(ms) => {
                    pushHistory();
                    resizeCueLeft(cueIndex, ms);
                  }}
                  onSetPlayhead={() => {
                    pushHistory();
                    resizeCueLeft(cueIndex, currentMs);
                  }}
                />
                <span className="text-xs text-[var(--color-fg-faint)]">→</span>
                <TimeControl
                  label={t("transcription.editor.timeEnd")}
                  valueMs={cue.endMs}
                  onCommit={(ms) => {
                    pushHistory();
                    resizeCueRight(cueIndex, ms);
                  }}
                  onSetPlayhead={() => {
                    pushHistory();
                    resizeCueRight(cueIndex, currentMs);
                  }}
                />
                <span className="flex-1" />
                <span className="flex items-center gap-0.5">
                  <button
                    type="button"
                    title={t("transcription.editor.splitCueTitle")}
                    className={rowIconButton}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={(event) => {
                      event.stopPropagation();
                      splitCue(cue);
                    }}
                  >
                    <Split className="h-3.5 w-3.5" strokeWidth={1.4} aria-hidden />
                  </button>
                  <button
                    type="button"
                    title={t("transcription.editor.mergeNextTitle")}
                    className={rowIconButton}
                    disabled={index === cues.length - 1}
                    onClick={(event) => {
                      event.stopPropagation();
                      mergeWithNext(cue);
                    }}
                  >
                    <Combine className="h-3.5 w-3.5" strokeWidth={1.4} aria-hidden />
                  </button>
                  <button type="button" title={t("transcription.editor.insertBelowTitle")} className={rowIconButton} onClick={(event) => {
                    event.stopPropagation();
                    insertAfter(cue);
                  }}>
                    <Plus className="h-3.5 w-3.5" strokeWidth={1.4} aria-hidden />
                  </button>
                  <button
                    type="button"
                    title={t("transcription.editor.deleteCueTitle")}
                    className={cn(rowIconButton, "hover:text-[var(--color-err)]")}
                    onClick={(event) => {
                      event.stopPropagation();
                      deleteCue(cue.id);
                    }}
                  >
                    <Trash2 className="h-3.5 w-3.5" strokeWidth={1.4} aria-hidden />
                  </button>
                </span>
              </div>
              <CueTextarea
                value={cue.text}
                className="mt-1.5"
                onChange={(text) => updateCueText(cue.id, { text })}
                onFocus={() => {
                  textEditSnapshotRef.current = cues;
                }}
                onBlur={() => {
                  const before = textEditSnapshotRef.current;
                  textEditSnapshotRef.current = null;
                  if (before && before !== cues) pushHistory(before);
                }}
                textareaRef={(node) => {
                  cueTextRefs.current[cue.id] = node;
                }}
              />
            </div>
          );
        })}
      </ScrollFade>

      {compact ? (
        !mediaSrc && emptyMediaNotice ? (
          <div className="flex h-[48px] flex-none items-center justify-between gap-3 border-t border-[var(--color-line)] bg-[var(--color-bg-stage)]/55 px-5 text-xs text-[var(--color-fg-subtle)]">
            {emptyMediaNotice}
          </div>
        ) : (
          <AudioTransportBar
            playing={playing}
            currentMs={currentMs}
            durationMs={totalMs}
            rate={rate}
            muted={muted}
            disabled={!mediaSrc || playbackError}
            waveform={waveformColumns}
            waveformLoading={waveformLoading}
            showTenths
            onTogglePlay={() => void togglePlay()}
            onSeek={seek}
            onCycleRate={cycleRate}
            onToggleMute={() => setMuted((v) => !v)}
          />
        )
      ) : null}

      {(!compact || footer) && (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--color-line)] px-4 py-2.5">
          <span className="text-xs text-[var(--color-fg-subtle)]">{t("transcription.editor.totalCues", { count: cues.length })}</span>
          {footer && <span className="flex flex-wrap items-center gap-2">{footer}</span>}
        </div>
      )}
    </div>
  );
}
