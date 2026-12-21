import { create } from "zustand";
import { t } from "@/i18n";
import { isLinux, isMacOS } from "@/lib/platform";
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
  statusText: t("common.dictation.idleStatus"),
  statusTone: "",
  latestText: "",
  liveText: "",
  log: "",
  phase: "idle",
  recording: false,
  shortcutLabel: isMacOS ? "Fn" : isLinux ? "Ctrl + Shift + Space" : "Caps Lock",
  shortcut: isLinux
    ? { keyCode: "Space", ctrl: true, shift: true, alt: false, meta: false, capsLock: false }
    : { keyCode: isMacOS ? "Fn" : "CapsLock", ctrl: false, shift: false, alt: false, meta: false, capsLock: false },
  extraShortcuts: [],
  profiles: [],
  injectMethod: isLinux ? "type" : "paste",
  pressHoldMode: false,
  activeAppContext: undefined,
}));
