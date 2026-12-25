import { t, type MessageKey } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import {
  useDictationStore,
  type ActiveAppContextSummary,
  type DictationPhase,
} from "@/store/useDictationStore";
import {
  isCapturing,
  setInjectMethod,
  setPressHoldMode,
  setMainShortcut,
  loadDictationSettings,
  handleCaptureLockKey,
  configureHotkeys,
} from "./hotkeys";

export {
  isCapturing,
  setInjectMethod,
  setPressHoldMode,
  setShortPressSettings,
  setMainShortcut,
  updateExtraShortcuts,
  loadDictationSettings,
  handleCaptureLockKey,
} from "./hotkeys";

type RuntimePayload = {
  phase?: "idle" | "waitingForVoice" | "recording" | "finishing" | "processingFile" | "injecting" | "failed";
  recording?: boolean;
  text?: string;
  error?: string | null;
  activeAppContext?: ActiveAppContextSummary | null;
};

const PHASE_LABEL_KEYS: Record<DictationPhase, MessageKey> = {
  idle: "dictation.controller.status.idle",
  waitingForVoice: "dictation.controller.status.waitingForVoice",
  recording: "dictation.controller.status.recording",
  finishing: "dictation.controller.status.finishing",
  processingFile: "dictation.controller.status.processingFile",
  injecting: "dictation.controller.status.injecting",
  failed: "dictation.controller.status.failed",
};

function phaseLabel(phase: DictationPhase): string {
  return t(PHASE_LABEL_KEYS[phase] ?? PHASE_LABEL_KEYS.idle);
}

configureHotkeys({
  setStatus: (statusText, statusTone = "") => useDictationStore.setState({ statusText, statusTone }),
});

export function applyDictationRuntime(payload: RuntimePayload) {
  const phase: DictationPhase = payload.phase || "idle";
  const error = payload.error || "";
  const active = phase !== "idle" && phase !== "failed";
  useDictationStore.setState({
    phase,
    recording: !!payload.recording,
    latestText: payload.text || useDictationStore.getState().latestText,
    liveText: active ? (payload.text ?? useDictationStore.getState().liveText) : "",
    statusText: error ? t("dictation.controller.error", { error }) : phaseLabel(phase),
    statusTone: error || phase === "failed" ? "err" : phase === "idle" ? "" : "ok",
    activeAppContext: payload.activeAppContext ?? useDictationStore.getState().activeAppContext,
  });
}

export async function loadDictationRuntime() {
  const runtime = await cmd<RuntimePayload>(CMD.getDictationRuntime);
  applyDictationRuntime({ ...runtime, recording: runtime.phase === "recording" || runtime.phase === "waitingForVoice" });
}

async function invokeRuntime(command: string) {
  try { await cmd(command); }
  catch (error) { useDictationStore.setState({ statusText: t("dictation.controller.error", { error: String(error) }), statusTone: "err" }); }
}
export async function toggleDictation() { await invokeRuntime(CMD.dictationToggle); }
export async function startDictationByShortcut() { await cmd(CMD.dictationStart); }
export async function stopDictationByShortcut() { await cmd(CMD.dictationStop); }
export async function onCancelKey() { await cmd(CMD.dictationCancel); }
export async function cancelDictation() { await cmd(CMD.dictationCancel); }
export function shutdownDictationMic() { /* 生命周期由 Rust 服务持有，不随 WebView 卸载。 */ }
export function clearDictLog() { useDictationStore.setState({ log: "" }); }
export function handleShortcutError(payload: { key_code?: string; message?: string }) {
  useDictationStore.setState({
    statusText: t("dictation.controller.shortcutError", {
      keyCode: payload.key_code || "?",
      message: payload.message || t("dictation.common.unknownError"),
    }),
    statusTone: "err",
  });
}
