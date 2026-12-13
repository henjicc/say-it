import { create } from "zustand";
import type { DictationProfile, ExtraDictationShortcut, ShortcutCombo } from "@/features/dictation/hotkeys";

type Tone = "" | "ok" | "err";

export type DictationPhase =
  | "idle"
  | "waitingForVoice"
  | "recording"
  | "finishing"
  | "processingFile"
  | "injecting"
  | "failed";

export type ActiveAppContextStatus =
  | "captured"
  | "empty"
  | "blocked"
  | "sensitive"
  | "timedOut"
  | "unsupported"
  | "failed";

export interface ActiveAppContextSummary {
  status: ActiveAppContextStatus;
  captureMethod: "nativeText" | "ocr";
  source?: "accessibility" | "ia2Text" | "uiaTextPattern" | "win32Message" | "officeNative" | "msaa" | "clipboardDeep" | "ocr" | null;
  appName: string;
  processName: string;
  windowTitle?: string | null;
  preview: string;
  elapsedMs: number;
  truncated: boolean;
}

interface DictationState {
  statusText: string;
  statusTone: Tone;
  latestText: string;
  liveText: string;
  log: string;
  phase: DictationPhase;
  recording: boolean;
  shortcutLabel: string;
  shortcut: ShortcutCombo;
  extraShortcuts: ExtraDictationShortcut[];
  profiles: DictationProfile[];
  injectMethod: "paste" | "type";
  pressHoldMode: boolean;
  activeAppContext?: ActiveAppContextSummary;
}

export const useDictationStore = create<DictationState>(() => ({
  statusText: "语音输入未激活",
  statusTone: "",
  latestText: "",
  liveText: "",
  log: "",
  phase: "idle",
  recording: false,
  shortcutLabel: "Caps Lock",
  shortcut: { keyCode: "CapsLock", ctrl: false, shift: false, alt: false, meta: false, capsLock: false },
  extraShortcuts: [],
  profiles: [],
  injectMethod: "paste",
  pressHoldMode: false,
  activeAppContext: undefined,
}));
