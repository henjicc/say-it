import { CMD, cmd, cmdSilent } from "@/lib/tauri";
import { t } from "@/i18n";
import { useSubtitleStore, type SubtitlePrefs } from "@/store/useSubtitleStore";
import { exportTranscriptionFile } from "@/features/transcription/controller";
import type { EditableCue, ExportFormat } from "@/features/transcription/subtitles";
import {
  configureSubtitleHotkeys,
  setSubtitleShortcut,
  clearSubtitleShortcut,
  isSubtitleCapturing,
  loadSubtitleShortcut,
  installSubtitleFocusHotkeyFallback,
  handleForwardedSubtitleKeydown,
  handleForwardedSubtitleKeyup,
} from "./hotkeys";

export {
  setSubtitleShortcut,
  clearSubtitleShortcut,
  isSubtitleCapturing,
  loadSubtitleShortcut,
  installSubtitleFocusHotkeyFallback,
  handleForwardedSubtitleKeydown,
  handleForwardedSubtitleKeyup,
} from "./hotkeys";

export interface SubtitleRuntimeSnapshot {
  phase: "idle" | "waitingForVoice" | "running" | "reconnecting" | "stopping" | "failed";
  sessionId?: string;
  previewActive?: boolean;
  originalText: string;
  translationText: string;
  obsOutputActive: boolean;
  recordCount?: number;
  /** 致命失败：整个字幕会话已停止，伴随 phase === "failed"。 */
  error?: string;
  /** 翻译失败：字幕本身仍在滚动，只是译文出不来，phase 不变。 */
  translationError?: string;
}

export interface SubtitleTranscriptEntry {
  id: number;
  beginMs: number;
  endMs: number;
  original: string;
  translation: string;
}

export const LIVE_SUBTITLE_EXPORT_FORMATS: readonly ExportFormat[] = ["srt", "vtt", "txt"];

function applyRuntime(snapshot: SubtitleRuntimeSnapshot) {
  const running = !["idle", "failed"].includes(snapshot.phase);
  const waiting = snapshot.phase === "waitingForVoice";
  const reconnecting = snapshot.phase === "reconnecting";
  const failed = snapshot.phase === "failed";
  useSubtitleStore.getState().setRuntime({
    running,
    previewActive: snapshot.previewActive === true,
    latestText: snapshot.originalText || "",
    obsOutputActive: snapshot.obsOutputActive === true,
    recordCount: typeof snapshot.recordCount === "number" ? snapshot.recordCount : 0,
    // 翻译失败是非致命的，phase 仍是 running/waitingForVoice。原先只在 failed 时
    // 展示 error，其余一律覆盖成「实时字幕已开启」，于是翻译供应商未启用/欠费时
    // 用户只看到译文永远空白 + 绿色的"已开启"，三处 UI 都没有任何线索。
    statusText: failed
      ? snapshot.error || t("subtitles.runtime.failed")
      : snapshot.translationError
        ? snapshot.translationError
        : reconnecting
          ? t("subtitles.runtime.reconnecting")
          : waiting
            ? t("subtitles.runtime.waiting")
            : running
              ? t("subtitles.runtime.running")
              : t("subtitles.runtime.idle"),
    statusTone: failed || snapshot.translationError ? "err" : running ? "ok" : "",
  });
}

export async function loadSubtitleRuntime() {
  applyRuntime(await cmd<SubtitleRuntimeSnapshot>(CMD.getSubtitleRuntime));
}

export function applySubtitleRuntime(snapshot: SubtitleRuntimeSnapshot) {
  applyRuntime(snapshot);
}

configureSubtitleHotkeys({
  setStatus: (statusText, statusTone = "") => useSubtitleStore.getState().setRuntime({ statusText, statusTone }),
  toggle: () => toggleSubtitles(),
});

export function handleSubtitleShortcutError(payload: { key_code?: string; message?: string }) {
  useSubtitleStore.getState().setRuntime({
    statusText: t("subtitles.runtime.shortcutRegisterFailed", {
      key: payload.key_code || "?",
      message: payload.message || t("subtitles.runtime.unknownError"),
    }),
    statusTone: "err",
  });
}

export async function toggleSubtitles() {
  try {
    await cmd(CMD.subtitleToggle);
    await loadSubtitleRuntime().catch(() => undefined);
  } catch (error) {
    useSubtitleStore.getState().setRuntime({ statusText: t("subtitles.runtime.toggleFailed", { error: String(error) }), statusTone: "err" });
  }
}

export async function shutdownSubtitles() {
  await cmdSilent(CMD.subtitleStop);
  await loadSubtitleRuntime().catch(() => undefined);
}

export async function syncSubtitleIndicator(prefs: SubtitlePrefs = useSubtitleStore.getState().prefs) {
  try {
    await cmd(CMD.syncSubtitlePresentation, { previewPrefs: prefs });
  } catch (error) {
    useSubtitleStore.getState().setRuntime({ statusText: t("subtitles.runtime.styleSyncFailed", { error: String(error) }), statusTone: "err" });
  }
}

export async function showSubtitlePreview(prefs: SubtitlePrefs) {
  if (useSubtitleStore.getState().running) return;
  try {
    await cmd(CMD.showSubtitlePreview, { prefs });
    await loadSubtitleRuntime();
  } catch (error) {
    useSubtitleStore.getState().setRuntime({ statusText: t("subtitles.runtime.previewFailed", { error: String(error) }), statusTone: "err" });
  }
}

export async function hideSubtitlePreview() {
  try {
    await cmd(CMD.hideSubtitlePreview);
    await loadSubtitleRuntime();
  } catch (error) {
    useSubtitleStore.getState().setRuntime({ statusText: t("subtitles.runtime.hidePreviewFailed", { error: String(error) }), statusTone: "err" });
  }
}

/** 按当前双语显示设置把实时字幕记录转为可导出的时间轴条目。 */
export function transcriptEntriesToCues(
  entries: readonly SubtitleTranscriptEntry[],
  prefs: Pick<SubtitlePrefs, "translationEnabled" | "translationLayout" | "translationOrder">,
): EditableCue[] {
  const cues: EditableCue[] = [];
  for (const entry of entries) {
    const original = entry.original.trim();
    const translation = entry.translation.trim();
    let text = original;
    if (prefs.translationEnabled && translation) {
      if (prefs.translationLayout === "translationOnly") {
        text = translation;
      } else if (original) {
        text = prefs.translationOrder === "translationFirst"
          ? `${translation}\n${original}`
          : `${original}\n${translation}`;
      } else {
        text = translation;
      }
    }
    if (!text) continue;
    cues.push({
      id: `live-${entry.id}`,
      beginMs: entry.beginMs,
      endMs: Math.max(entry.beginMs + 300, entry.endMs),
      text,
    });
  }
  return cues;
}

function defaultLiveSubtitleFileName(now = new Date()): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
  return `${t("subtitles.live.exportDefaultName")}-${stamp}.srt`;
}

export async function exportLiveSubtitles(format: ExportFormat): Promise<string | null> {
  const entries = await cmd<SubtitleTranscriptEntry[]>(CMD.getSubtitleTranscript);
  const cues = transcriptEntriesToCues(entries, useSubtitleStore.getState().prefs);
  if (cues.length === 0) {
    throw new Error(t("subtitles.live.exportEmpty"));
  }
  return exportTranscriptionFile(format, cues, {
    path: "",
    name: defaultLiveSubtitleFileName(),
    size: 0,
  });
}
