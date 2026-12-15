import { t } from "@/i18n";
import { CMD, cmd, cmdSilent } from "@/lib/tauri";
import { useDictationStore } from "@/store/useDictationStore";
import { reportShortcutConflict } from "@/features/hotkeys/conflictFeedback";
import { isMacOS, shortcutModifierLabels } from "@/lib/platform";

type Tone = "" | "ok" | "err";

interface HotkeyHooks {
  setStatus: (text: string, tone?: Tone) => void;
}

export interface ShortcutCombo {
  keyCode: string;
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  meta: boolean;
  capsLock?: boolean;
}

export const EMPTY_SHORTCUT: ShortcutCombo = {
  keyCode: "",
  ctrl: false,
  shift: false,
  alt: false,
  meta: false,
  capsLock: false,
};

export type ProfileProcessingMode =
  | "inherit"
  | "raw"
  | "localOnly"
  | "smartOnly"
  | "smartAndLocal";

export type ShortcutTriggerMode = "toggle" | "pressHold";
export type ProfilePolishLevel = "light" | "medium" | "high";

export interface DictationProfile extends ShortcutCombo {
  id: string;
  name: string;
  enabled: boolean;
  matchers: string[];
  triggerMode: ShortcutTriggerMode;
  asrModel: string | null;
  smartLlmProviderId: string | null;
  smartLlmModel: string | null;
  activeAppContextEnabled: boolean | null;
  activeAppContextRedactionEnabled: boolean | null;
  contextNote: string | null;
  processingMode: ProfileProcessingMode;
  polishLevel: ProfilePolishLevel | null;
  smartTemplateId: string | null;
  autoIntentEnabled: boolean | null;
  smartProcessingMinChars: number | null;
  injectMethod: "paste" | "type" | null;
}

export interface ExtraDictationShortcut extends ShortcutCombo {
  id: string;
  triggerMode: ShortcutTriggerMode;
}

export const MAX_DICTATION_PROFILES = 100;
export const MAX_DICTATION_SHORTCUT_PROFILES = 8;
export const MAX_DICTATION_EXTRA_SHORTCUTS = 4;
export const MAX_PROFILE_CONTEXT_NOTE_CHARS = 500;

let hooks: HotkeyHooks = { setStatus: () => {} };
let mainShortcut: ShortcutCombo = {
  keyCode: "CapsLock",
  ctrl: false,
  shift: false,
  alt: false,
  meta: false,
  capsLock: false,
};
let dictInjectMethod: "paste" | "type" = "paste";
let dictPressHoldMode = false;
let dictExtraShortcuts: ExtraDictationShortcut[] = [];
let dictProfiles: DictationProfile[] = [];
let settingsMutationRevision = 0;

interface DictationSettingsSnapshot {
  mainShortcut: ShortcutCombo;
  injectMethod: "paste" | "type";
  pressHoldMode: boolean;
  extraShortcuts: ExtraDictationShortcut[];
  profiles: DictationProfile[];
}

let persistedSettings: DictationSettingsSnapshot | null = null;
let settingsSaveQueue: Promise<void> = Promise.resolve();

export function configureHotkeys(next: HotkeyHooks) {
  hooks = next;
}

const KEY_DISPLAY_NAMES: Record<string, string> = {
  Fn: "Fn",
  CapsLock: "Caps Lock",
  Space: "Space",
  Enter: "Enter",
  Tab: "Tab",
  Backspace: "Backspace",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Semicolon: ";",
  Quote: "'",
  Comma: ",",
  Period: ".",
  Slash: "/",
  ArrowLeft: "←",
  ArrowUp: "↑",
  ArrowRight: "→",
  ArrowDown: "↓",
  PageUp: "PgUp",
  PageDown: "PgDn",
  ScrollLock: "Scroll Lock",
  NumLock: "Num Lock",
  PrintScreen: "PrtSc",
  NumpadAdd: "Num +",
  NumpadSubtract: "Num -",
  NumpadMultiply: "Num *",
  NumpadDivide: "Num /",
  NumpadDecimal: "Num .",
};

export function prettyKeyName(code: string): string {
  if (!code) return "";
  if (code === "MouseX1") return t("dictation.hotkeys.key.mouseX1");
  if (code === "MouseX2") return t("dictation.hotkeys.key.mouseX2");
  if (code === "MediaPlayPause") return t("dictation.hotkeys.key.mediaPlayPause");
  if (code === "MediaStop") return t("dictation.hotkeys.key.mediaStop");
  if (code === "MediaTrackNext") return t("dictation.hotkeys.key.mediaTrackNext");
  if (code === "MediaTrackPrevious") return t("dictation.hotkeys.key.mediaTrackPrevious");
  if (code === "AltRight") return isMacOS ? t("dictation.hotkeys.key.altRightMac") : t("dictation.hotkeys.key.altRightWin");
  if (code === "ControlRight") return t("dictation.hotkeys.key.controlRight");
  if (code === "ShiftRight") return t("dictation.hotkeys.key.shiftRight");
  if (KEY_DISPLAY_NAMES[code]) return KEY_DISPLAY_NAMES[code];
  if (code.startsWith("Key")) return code.slice(3);
  if (code.startsWith("Digit")) return code.slice(5);
  if (code.startsWith("Numpad") && code.length === 7 && /\d/.test(code[6])) return `Num ${code[6]}`;
  return code;
}

export function shortcutLabel(shortcut: ShortcutCombo): string {
  if (!shortcut.keyCode) return "";
  const parts: string[] = [];
  if (shortcut.capsLock) parts.push("Caps Lock");
  if (shortcut.ctrl) parts.push(shortcutModifierLabels.ctrl);
  if (shortcut.alt) parts.push(shortcutModifierLabels.alt);
  if (shortcut.shift) parts.push(shortcutModifierLabels.shift);
  if (shortcut.meta) parts.push(shortcutModifierLabels.meta);
  parts.push(prettyKeyName(shortcut.keyCode));
  return parts.join(" + ");
}

export function shortcutSignature(shortcut: ShortcutCombo): string {
  return [
    shortcut.capsLock ? "1" : "0",
    shortcut.ctrl ? "1" : "0",
    shortcut.shift ? "1" : "0",
    shortcut.alt ? "1" : "0",
    shortcut.meta ? "1" : "0",
    shortcut.keyCode,
  ].join(":");
}

export function comboLabel(): string {
  return shortcutLabel(mainShortcut);
}

function cloneProfile(profile: DictationProfile): DictationProfile {
  return { ...profile, matchers: [...profile.matchers] };
}

function cloneExtraShortcut(shortcut: ExtraDictationShortcut): ExtraDictationShortcut {
  return { ...shortcut };
}

function publishSettingsState() {
  useDictationStore.setState({
    shortcutLabel: comboLabel(),
    shortcut: { ...mainShortcut },
    extraShortcuts: dictExtraShortcuts.map(cloneExtraShortcut),
    profiles: dictProfiles.map(cloneProfile),
    injectMethod: dictInjectMethod,
    pressHoldMode: dictPressHoldMode,
  });
}

function settingsSnapshot(): DictationSettingsSnapshot {
  return {
    mainShortcut: { ...mainShortcut },
    injectMethod: dictInjectMethod,
    pressHoldMode: dictPressHoldMode,
    extraShortcuts: dictExtraShortcuts.map(cloneExtraShortcut),
    profiles: dictProfiles.map(cloneProfile),
  };
}

function applySettingsSnapshot(snapshot: DictationSettingsSnapshot) {
  mainShortcut = { ...snapshot.mainShortcut };
  dictInjectMethod = snapshot.injectMethod;
  dictPressHoldMode = snapshot.pressHoldMode;
  dictExtraShortcuts = snapshot.extraShortcuts.map(cloneExtraShortcut);
  dictProfiles = snapshot.profiles.map(cloneProfile);
  publishSettingsState();
}

async function sendDictationSettings(snapshot: DictationSettingsSnapshot) {
  await cmd(CMD.setDictationSettings, {
    settings: {
      key_code: snapshot.mainShortcut.keyCode,
      ctrl: snapshot.mainShortcut.ctrl,
      shift: snapshot.mainShortcut.shift,
      alt: snapshot.mainShortcut.alt,
      meta: snapshot.mainShortcut.meta,
      caps_lock: Boolean(snapshot.mainShortcut.capsLock),
      inject_method: snapshot.injectMethod,
      press_hold_mode: snapshot.pressHoldMode,
      extra_shortcuts: snapshot.extraShortcuts.map((item) => ({
        ...item,
        capsLock: Boolean(item.capsLock),
      })),
      profiles: snapshot.profiles.map((profile) => ({
        ...profile,
        capsLock: Boolean(profile.capsLock),
      })),
    },
  });
}

async function persistCurrentSettings() {
  const snapshot = settingsSnapshot();
  const revision = ++settingsMutationRevision;
  const pending = settingsSaveQueue.then(() => sendDictationSettings(snapshot));
  settingsSaveQueue = pending.catch(() => {});
  try {
    await pending;
    persistedSettings = snapshot;
  } catch (error) {
    if (revision === settingsMutationRevision && persistedSettings) {
      applySettingsSnapshot(persistedSettings);
    }
    throw error;
  }
}

const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "ShiftLeft",
  "ShiftRight",
  "AltLeft",
  "AltRight",
  "MetaLeft",
  "MetaRight",
]);
const STANDALONE_RIGHT_MODIFIERS = new Set(["AltRight", "ControlRight", "ShiftRight"]);

interface ActiveCapture {
  complete: (shortcut: ShortcutCombo) => void | Promise<void>;
  cancel: () => void;
  onPreview?: (preview: string) => void;
  capsHeld: boolean;
  capsChordUsed: boolean;
  ctrlHeld: boolean;
  shiftHeld: boolean;
  altHeld: boolean;
  metaHeld: boolean;
  pressedModCodes: Set<string>;
  standaloneRightMod: string | null;
}

let activeCapture: ActiveCapture | null = null;

function buildCapturePreview(capture: ActiveCapture): string {
  if (capture.standaloneRightMod) {
    return `${prettyKeyName(capture.standaloneRightMod)} + …`;
  }
  const parts: string[] = [];
  if (capture.capsHeld) parts.push("Caps Lock");
  if (capture.ctrlHeld) parts.push(shortcutModifierLabels.ctrl);
  if (capture.altHeld) parts.push(shortcutModifierLabels.alt);
  if (capture.shiftHeld) parts.push(shortcutModifierLabels.shift);
  if (capture.metaHeld) parts.push(shortcutModifierLabels.meta);
  return parts.length > 0 ? `${parts.join(" + ")} + …` : "";
}

function teardownCapture(notifyCancel: boolean) {
  const capture = activeCapture;
  activeCapture = null;
  window.removeEventListener("keydown", onCaptureKeydown, true);
  window.removeEventListener("keyup", onCaptureKeyup, true);
  window.removeEventListener("mousedown", onCaptureMouseDown, true);
  window.removeEventListener("mouseup", suppressSideButtonEvent, true);
  window.removeEventListener("auxclick", suppressSideButtonEvent, true);
  cmdSilent(CMD.setHotkeyCapturing, { active: false });
  if (notifyCancel) capture?.cancel();
}

export function beginShortcutCapture(
  complete: (shortcut: ShortcutCombo) => void | Promise<void>,
  cancel: () => void,
  onPreview?: (preview: string) => void,
): () => void {
  teardownCapture(true);
  const capture: ActiveCapture = {
    complete,
    cancel,
    onPreview,
    capsHeld: false,
    capsChordUsed: false,
    ctrlHeld: false,
    shiftHeld: false,
    altHeld: false,
    metaHeld: false,
    pressedModCodes: new Set(),
    standaloneRightMod: null,
  };
  activeCapture = capture;
  window.addEventListener("keydown", onCaptureKeydown, true);
  window.addEventListener("keyup", onCaptureKeyup, true);
  window.addEventListener("mousedown", onCaptureMouseDown, true);
  window.addEventListener("mouseup", suppressSideButtonEvent, true);
  window.addEventListener("auxclick", suppressSideButtonEvent, true);
  cmdSilent(CMD.setHotkeyCapturing, { active: true });
  return () => {
    if (activeCapture === capture) teardownCapture(true);
  };
}

function mouseSideButtonCode(button: number): string | null {
  if (button === 3) return "MouseX1";
  if (button === 4) return "MouseX2";
  return null;
}

function suppressSideButtonEvent(event: MouseEvent) {
  if (mouseSideButtonCode(event.button)) {
    event.preventDefault();
    event.stopPropagation();
  }
}

async function onCaptureMouseDown(event: MouseEvent) {
  const code = mouseSideButtonCode(event.button);
  if (!code) return;
  event.preventDefault();
  event.stopPropagation();
  const capture = activeCapture;
  if (!capture) return;
  capture.standaloneRightMod = null;
  if (capture.capsHeld) capture.capsChordUsed = true;
  await finishCapture({
    keyCode: code,
    ctrl: event.ctrlKey || capture.ctrlHeld,
    shift: event.shiftKey || capture.shiftHeld,
    alt: event.altKey || capture.altHeld,
    meta: event.metaKey || capture.metaHeld,
    capsLock: capture.capsHeld,
  });
}

async function finishCapture(shortcut: ShortcutCombo) {
  const capture = activeCapture;
  if (!capture) return;
  teardownCapture(false);
  await capture.complete({
    keyCode: shortcut.keyCode,
    ctrl: Boolean(shortcut.ctrl),
    shift: Boolean(shortcut.shift),
    alt: Boolean(shortcut.alt),
    meta: Boolean(shortcut.meta),
    capsLock: Boolean(shortcut.capsLock),
  });
}

async function onCaptureKeydown(event: KeyboardEvent) {
  event.preventDefault();
  event.stopPropagation();
  const capture = activeCapture;
  if (!capture) return;

  capture.ctrlHeld = event.ctrlKey || event.code === "ControlLeft" || event.code === "ControlRight";
  capture.shiftHeld = event.shiftKey || event.code === "ShiftLeft" || event.code === "ShiftRight";
  capture.altHeld = event.altKey || event.code === "AltLeft" || event.code === "AltRight";
  capture.metaHeld = event.metaKey || event.code === "MetaLeft" || event.code === "MetaRight";

  if (event.code === "Escape") {
    teardownCapture(true);
    return;
  }

  if (MODIFIER_CODES.has(event.code)) {
    capture.pressedModCodes.add(event.code);
    if (!isMacOS && STANDALONE_RIGHT_MODIFIERS.has(event.code) && capture.pressedModCodes.size === 1 && !capture.capsHeld) {
      capture.standaloneRightMod = event.code;
    } else {
      capture.standaloneRightMod = null;
    }
    capture.onPreview?.(buildCapturePreview(capture));
    return;
  }

  capture.standaloneRightMod = null;
  if (capture.capsHeld) capture.capsChordUsed = true;
  await finishCapture({
    keyCode: event.code,
    ctrl: event.ctrlKey,
    shift: event.shiftKey,
    alt: event.altKey,
    meta: event.metaKey,
    capsLock: capture.capsHeld,
  });
}

async function onCaptureKeyup(event: KeyboardEvent) {
  const capture = activeCapture;
  if (!capture) return;
  event.preventDefault();
  event.stopPropagation();
  capture.pressedModCodes.delete(event.code);

  if (capture.standaloneRightMod === event.code) {
    capture.standaloneRightMod = null;
    await finishCapture({
      keyCode: event.code,
      ctrl: false,
      shift: false,
      alt: false,
      meta: false,
      capsLock: false,
    });
    return;
  }

  if (event.code === "ControlLeft" || event.code === "ControlRight") capture.ctrlHeld = event.ctrlKey;
  if (event.code === "ShiftLeft" || event.code === "ShiftRight") capture.shiftHeld = event.shiftKey;
  if (event.code === "AltLeft" || event.code === "AltRight") capture.altHeld = event.altKey;
  if (event.code === "MetaLeft" || event.code === "MetaRight") capture.metaHeld = event.metaKey;
  capture.onPreview?.(buildCapturePreview(capture));
}

const LOCK_KEY_VK_TO_CODE: Record<number, string> = {
  0x05: "MouseX1",
  0x06: "MouseX2",
  0x14: "CapsLock",
  0x90: "NumLock",
  0x91: "ScrollLock",
  0xb0: "MediaTrackNext",
  0xb1: "MediaTrackPrevious",
  0xb2: "MediaStop",
  0xb3: "MediaPlayPause",
  0x100: "Fn",
};

export function handleCaptureLockKey(vk: number, down?: boolean) {
  const code = LOCK_KEY_VK_TO_CODE[vk];
  const capture = activeCapture;
  if (!code || !capture) return;

  if (code === "CapsLock" && typeof down === "boolean" && !isMacOS) {
    if (down) {
      capture.capsHeld = true;
      capture.capsChordUsed = false;
      capture.standaloneRightMod = null;
      capture.onPreview?.(buildCapturePreview(capture));
    } else {
      const wasHeld = capture.capsHeld;
      const chordUsed = capture.capsChordUsed;
      capture.capsHeld = false;
      if (wasHeld && !chordUsed) {
        void finishCapture({
          keyCode: "CapsLock",
          ctrl: capture.ctrlHeld,
          shift: capture.shiftHeld,
          alt: capture.altHeld,
          meta: capture.metaHeld,
          capsLock: false,
        });
      } else {
        capture.onPreview?.(buildCapturePreview(capture));
      }
    }
    return;
  }

  if (down === false) return;
  if (capture.capsHeld) capture.capsChordUsed = true;
  void finishCapture({
    keyCode: code,
    ctrl: capture.ctrlHeld,
    shift: capture.shiftHeld,
    alt: capture.altHeld,
    meta: capture.metaHeld,
    capsLock: capture.capsHeld,
  });
}

export async function setMainShortcut(shortcut: ShortcutCombo) {
  mainShortcut = { ...shortcut };
  publishSettingsState();
  try {
    await persistCurrentSettings();
    hooks.setStatus("");
  } catch (error) {
    if (!reportShortcutConflict(error)) hooks.setStatus(t("dictation.hotkeys.setFailed", { error: String(error) }), "err");
    throw error;
  }
}

export function isCapturing() {
  return activeCapture !== null;
}

export function getInjectMethod() {
  return dictInjectMethod;
}

export async function setInjectMethod(method: "paste" | "type") {
  dictInjectMethod = method === "type" ? "type" : "paste";
  publishSettingsState();
  try {
    await persistCurrentSettings();
    hooks.setStatus("");
  } catch (error) {
    hooks.setStatus(t("dictation.common.saveFailed", { error: String(error) }), "err");
  }
}

export async function setPressHoldMode(enabled: boolean) {
  const previous = dictPressHoldMode;
  dictPressHoldMode = enabled;
  publishSettingsState();
  try {
    await persistCurrentSettings();
    hooks.setStatus("");
  } catch (error) {
    dictPressHoldMode = previous;
    publishSettingsState();
    if (!reportShortcutConflict(error)) hooks.setStatus(t("dictation.common.saveFailed", { error: String(error) }), "err");
    throw error;
  }
}

export async function updateExtraShortcuts(next: ExtraDictationShortcut[]) {
  dictExtraShortcuts = next.slice(0, MAX_DICTATION_EXTRA_SHORTCUTS).map(cloneExtraShortcut);
  publishSettingsState();
  try {
    await persistCurrentSettings();
    hooks.setStatus("");
  } catch (error) {
    if (!reportShortcutConflict(error)) hooks.setStatus(t("dictation.hotkeys.extraSaveFailed", { error: String(error) }), "err");
    throw error;
  }
}

export async function updateDictationProfiles(next: DictationProfile[]) {
  dictProfiles = next.map(cloneProfile);
  publishSettingsState();
  try {
    await persistCurrentSettings();
    hooks.setStatus("");
  } catch (error) {
    if (!reportShortcutConflict(error)) hooks.setStatus(t("dictation.hotkeys.profilesSaveFailed", { error: String(error) }), "err");
    throw error;
  }
}

export async function pruneDictationProfileTemplates(validTemplateIds: Iterable<string>) {
  const valid = new Set(validTemplateIds);
  const next = dictProfiles.map((profile) =>
    profile.smartTemplateId && !valid.has(profile.smartTemplateId)
      ? { ...profile, smartTemplateId: null }
      : profile,
  );
  if (next.some((profile, index) => profile !== dictProfiles[index])) {
    await updateDictationProfiles(next);
  }
}

function normalizeOptionalString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

function normalizeOptionalBool(value: unknown): boolean | null {
  return typeof value === "boolean" ? value : null;
}

function normalizeProfile(value: Partial<DictationProfile>): DictationProfile | null {
  if (typeof value.id !== "string" || !value.id.trim()) return null;
  const mode = value.processingMode;
  const processingMode: ProfileProcessingMode =
    mode === "raw" || mode === "localOnly" || mode === "smartOnly" || mode === "smartAndLocal"
      ? mode
      : "inherit";
  const polishLevel: ProfilePolishLevel | null =
    value.polishLevel === "light" || value.polishLevel === "medium" || value.polishLevel === "high"
      ? value.polishLevel
      : null;
  const smartLlmProviderId = normalizeOptionalString(value.smartLlmProviderId);
  const matchers = Array.isArray(value.matchers)
    ? Array.from(new Set(
        value.matchers
          .filter((item): item is string => typeof item === "string")
          .map((item) => item.trim())
          .filter(Boolean),
      ))
    : [];
  return {
    id: value.id.trim(),
    name: typeof value.name === "string" ? value.name : "",
    enabled: value.enabled !== false,
    matchers,
    triggerMode: value.triggerMode === "pressHold" ? "pressHold" : "toggle",
    keyCode: typeof value.keyCode === "string" ? value.keyCode : "",
    ctrl: value.ctrl === true,
    shift: value.shift === true,
    alt: value.alt === true,
    meta: value.meta === true,
    capsLock: value.capsLock === true,
    asrModel: normalizeOptionalString(value.asrModel),
    smartLlmProviderId,
    smartLlmModel: smartLlmProviderId ? normalizeOptionalString(value.smartLlmModel) : null,
    activeAppContextEnabled: normalizeOptionalBool(value.activeAppContextEnabled),
    activeAppContextRedactionEnabled: normalizeOptionalBool(value.activeAppContextRedactionEnabled),
    contextNote: normalizeOptionalString(value.contextNote),
    processingMode,
    polishLevel,
    smartTemplateId: normalizeOptionalString(value.smartTemplateId),
    autoIntentEnabled: normalizeOptionalBool(value.autoIntentEnabled),
    smartProcessingMinChars:
      typeof value.smartProcessingMinChars === "number" && value.smartProcessingMinChars >= 0
        ? Math.min(10_000, Math.round(value.smartProcessingMinChars))
        : null,
    injectMethod: value.injectMethod === "paste" || value.injectMethod === "type" ? value.injectMethod : null,
  };
}

function normalizeExtraShortcut(value: Partial<ExtraDictationShortcut>): ExtraDictationShortcut | null {
  if (typeof value.id !== "string" || !value.id.trim()) return null;
  return {
    id: value.id.trim(),
    keyCode: typeof value.keyCode === "string" ? value.keyCode : "",
    ctrl: value.ctrl === true,
    shift: value.shift === true,
    alt: value.alt === true,
    meta: value.meta === true,
    capsLock: value.capsLock === true,
    triggerMode: value.triggerMode === "pressHold" ? "pressHold" : "toggle",
  };
}

export async function loadDictationSettings() {
  try {
    const d = await cmd<{
      key_code?: string;
      ctrl?: boolean;
      shift?: boolean;
      alt?: boolean;
      meta?: boolean;
      caps_lock?: boolean;
      inject_method?: "paste" | "type";
      press_hold_mode?: boolean;
      extra_shortcuts?: Partial<ExtraDictationShortcut>[];
      profiles?: Partial<DictationProfile>[];
    }>(CMD.getDictationSettings);
    mainShortcut = {
      keyCode: d.key_code ?? "",
      ctrl: d.ctrl === true,
      shift: d.shift === true,
      alt: d.alt === true,
      meta: d.meta === true,
      capsLock: d.caps_lock === true,
    };
    dictInjectMethod = d.inject_method === "type" ? "type" : "paste";
    dictPressHoldMode = d.press_hold_mode === true;
    dictExtraShortcuts = (d.extra_shortcuts ?? [])
      .map(normalizeExtraShortcut)
      .filter((item): item is ExtraDictationShortcut => item !== null)
      .slice(0, MAX_DICTATION_EXTRA_SHORTCUTS);
    dictProfiles = (d.profiles ?? [])
      .map(normalizeProfile)
      .filter((profile): profile is DictationProfile => profile !== null)
      .slice(0, MAX_DICTATION_PROFILES);
    persistedSettings = settingsSnapshot();
    publishSettingsState();
    hooks.setStatus(
      mainShortcut.keyCode
        ? t("dictation.hotkeys.readyWithShortcut", { shortcut: comboLabel() })
        : t("dictation.hotkeys.readyNoShortcut"),
    );
  } catch (error) {
    hooks.setStatus(t("dictation.hotkeys.loadFailed", { error: String(error) }), "err");
  }
}
