// 音频调校的 PCM 与 DSP 已在 Rust；前端只消费波形摘要和临时试听文件。
import { convertFileSrc } from "@tauri-apps/api/core";
import { t } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useAudioStore, emptyMeters, type PlaybackTrack } from "@/store/useAudioStore";

type Snapshot = { recording: boolean; rawWaveform: [number, number][]; processedWaveform: [number, number][]; stats?: { inLufs: number; outLufs: number; inPeakDb: number; outPeakDb: number; clippedSamples: number }; error?: string | null };
let rawCanvas: HTMLCanvasElement | null = null;
let processedCanvas: HTMLCanvasElement | null = null;
let last: Snapshot | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
let audio: HTMLAudioElement | null = null;

function draw(canvas: HTMLCanvasElement | null, points: [number, number][], color: string) {
  if (!canvas) return; const context = canvas.getContext("2d"); if (!context) return;
  const { width, height } = canvas; context.clearRect(0, 0, width, height); context.strokeStyle = "rgba(255,255,255,.12)"; context.beginPath(); context.moveTo(0, height / 2); context.lineTo(width, height / 2); context.stroke();
  context.strokeStyle = color; context.beginPath(); points.forEach(([min, max], index) => { const x = index * width / Math.max(1, points.length - 1); context.moveTo(x, (1 - (max + 1) / 2) * height); context.lineTo(x, (1 - (min + 1) / 2) * height); }); context.stroke();
}
function apply(snapshot: Snapshot) {
  last = snapshot; draw(rawCanvas, snapshot.rawWaveform, "#8a93b0"); draw(processedCanvas, snapshot.processedWaveform, "#fff");
  const stats = snapshot.stats; useAudioStore.setState({ recording: snapshot.recording, canPlay: !snapshot.recording && snapshot.rawWaveform.length > 0, meters: stats ? { olufs: `${stats.inLufs.toFixed(1)} LUFS`, orms: "-", opeak: stats.inPeakDb.toFixed(1), plufs: `${stats.outLufs.toFixed(1)} LUFS`, prms: "-", ppeak: stats.outPeakDb.toFixed(1), clip: String(stats.clippedSamples) } : { ...emptyMeters } });
}
export function setCanvases(raw: HTMLCanvasElement | null, processed: HTMLCanvasElement | null) { rawCanvas = raw; processedCanvas = processed; if (last) apply(last); }
export function applyAudioLabRuntime(snapshot: Snapshot) { apply(snapshot); if (snapshot.error) useAudioStore.setState({ recInfo: t("common.audioLab.recordFailed", { error: snapshot.error }), recTone: "err", recording: false }); }
export async function loadAudioLabRuntime() { applyAudioLabRuntime(await cmd<Snapshot>(CMD.getAudioLabRuntime)); }
/**
 * 连点保护：请求在途时再点一次会直接落到后端的重复启动路径。
 *
 * 后端已经挡住了重复启动，但前端按钮此前完全没有在途保护，用户每次手抖都要靠后端兜底，
 * 并且两次请求的返回顺序还会让界面状态来回跳。
 */
let toggling = false;
let processingRevision = 0;
export async function toggleRecord() { if (toggling) return; toggling = true; try { if (useAudioStore.getState().recording) { const snapshot = await cmd<Snapshot>(CMD.audioLabStop); apply(snapshot); await reprocess(); useAudioStore.setState({ recInfo: t("common.audioLab.recordDone"), recTone: "ok" }); } else { stopPlayback(); processingRevision += 1; const snapshot = await cmd<Snapshot>(CMD.audioLabStart, { deviceName: useDictPrefs.getState().prefs.micDeviceId || undefined }); apply(snapshot); useAudioStore.setState({ recInfo: t("common.audioLab.recording"), recTone: "" }); } } catch (error) { useAudioStore.setState({ recInfo: t("common.audioLab.recordFailed", { error: String(error) }), recTone: "err", recording: false }); } finally { toggling = false; } }
export async function reprocess() {
  const revision = ++processingRevision;
  try {
    const snapshot = await cmd<Snapshot>(CMD.audioLabReprocess, { params: useDictPrefs.getState().dspParams() });
    if (revision === processingRevision) apply(snapshot);
  } catch (error) {
    if (revision === processingRevision) throw error;
  }
}
export function paramChanged() { if (timer) clearTimeout(timer); timer = setTimeout(() => { void reprocess().catch((error) => useAudioStore.setState({ recInfo: t("common.audioLab.processFailed", { error: String(error) }), recTone: "err" })); }, 120); }
function ensureAudio() {
  if (audio) return audio;
  audio = new Audio();
  audio.addEventListener("ended", () => useAudioStore.setState({ playback: null }));
  return audio;
}
/** 同一音轨再点一次在暂停与继续之间切换；点另一条音轨从头播放那一条。 */
export async function togglePlay(track: PlaybackTrack) {
  const current = useAudioStore.getState().playback;
  const player = ensureAudio();
  try {
    if (current?.track === track) {
      if (current.paused) {
        await player.play();
        useAudioStore.setState({ playback: { track, paused: false } });
      } else {
        player.pause();
        useAudioStore.setState({ playback: { track, paused: true } });
      }
      return;
    }
    const path = await cmd<string>(CMD.audioLabAudioPath, { processed: track === "processed" });
    player.src = convertFileSrc(path);
    await player.play();
    useAudioStore.setState({ playback: { track, paused: false } });
  } catch (error) {
    useAudioStore.setState({ playback: null, recInfo: t("common.audioLab.playFailed", { error: String(error) }), recTone: "err" });
  }
}
export function stopPlayback() {
  if (audio) { audio.pause(); audio.removeAttribute("src"); audio.load(); }
  useAudioStore.setState({ playback: null });
}
/** 当前试听进度（0～1），由播放头按帧读取，不经过 store，避免每帧重渲染整页。 */
export function playbackProgress() {
  return audio && audio.duration > 0 ? audio.currentTime / audio.duration : 0;
}
export function resetParams() { useAudioStore.setState({ labStatus: "" }); paramChanged(); }
