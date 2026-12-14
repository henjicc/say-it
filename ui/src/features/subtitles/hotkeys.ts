import { CMD, cmd } from "@/lib/tauri";
import { t } from "@/i18n";
import { useSubtitleStore } from "@/store/useSubtitleStore";
import { reportShortcutConflict } from "@/features/hotkeys/conflictFeedback";
import {
  EMPTY_SHORTCUT,
  isCapturing,
  shortcutLabel,
  type ShortcutCombo,
} from "@/features/dictation/hotkeys";

type Tone = "" | "ok" | "err";

interface SubtitleHotkeyHooks {
  setStatus: (text: string, tone?: Tone) => void;
  toggle: () => void | Promise<void>;
}

let hooks: SubtitleHotkeyHooks = {
  setStatus: () => {},
  toggle: () => {},
};

// ---- 快捷键 ----
let subShortcut: ShortcutCombo = { ...EMPTY_SHORTCUT };
// 字幕热键是否已经被后端全局接管（Windows 低级键盘钩子 / 其它平台的全局快捷键）。
let subGlobalRegistered = false;

export function configureSubtitleHotkeys(next: SubtitleHotkeyHooks) {
  hooks = next;
}

export function subtitleComboLabel(): string {
  return shortcutLabel(subShortcut);
}

function updateSubtitleShortcutDisplay() {
  useSubtitleStore.getState().setRuntime({
    shortcut: { ...subShortcut },
    shortcutLabel: subtitleComboLabel(),
  });
}

async function saveSubtitleShortcut() {
  await cmd(CMD.setSubtitleShortcut, {
    settings: {
      key_code: subShortcut.keyCode,
      ctrl: subShortcut.ctrl,
      shift: subShortcut.shift,
      alt: subShortcut.alt,
      meta: subShortcut.meta,
      caps_lock: Boolean(subShortcut.capsLock),
    },
  });
  // 命令没报错就意味着后端已经按新配置重新注册（清空则是取消注册）。
  subGlobalRegistered = subShortcut.keyCode !== "";
}

export async function setSubtitleShortcut(next: ShortcutCombo) {
  const prev = { ...subShortcut };
  subShortcut = {
    keyCode: next.keyCode,
    ctrl: Boolean(next.ctrl),
    shift: Boolean(next.shift),
    alt: Boolean(next.alt),
    meta: Boolean(next.meta),
    capsLock: Boolean(next.capsLock),
  };
  updateSubtitleShortcutDisplay();
  try {
    await saveSubtitleShortcut();
    hooks.setStatus("");
  } catch (error) {
    subShortcut = prev;
    updateSubtitleShortcutDisplay();
    if (!reportShortcutConflict(error)) hooks.setStatus(t("subtitles.hotkey.setFailed", { error: String(error) }), "err");
  }
}

export async function clearSubtitleShortcut() {
  const prev = { ...subShortcut };
  subShortcut = { ...EMPTY_SHORTCUT };
  updateSubtitleShortcutDisplay();
  try {
    await saveSubtitleShortcut();
    hooks.setStatus("");
  } catch (error) {
    subShortcut = prev;
    updateSubtitleShortcutDisplay();
    hooks.setStatus(t("subtitles.hotkey.clearFailed", { error: String(error) }), "err");
  }
}

export function isSubtitleCapturing() {
  return isCapturing();
}

// ---- 焦点在本应用窗口时的热键兜底 ----
let focusHotkeyDown = false;

export interface KeySig {
  code?: string;
  ctrlKey?: boolean;
  shiftKey?: boolean;
  altKey?: boolean;
  metaKey?: boolean;
}

function matchesSubtitleHotkey(e: KeySig): boolean {
  return (
    !!subShortcut.keyCode &&
    !subShortcut.capsLock &&
    e.code === subShortcut.keyCode &&
    !!e.ctrlKey === subShortcut.ctrl &&
    !!e.shiftKey === subShortcut.shift &&
    !!e.altKey === subShortcut.alt &&
    !!e.metaKey === subShortcut.meta
  );
}

function handleSubtitleHotkeyKeydown(e: KeySig, preventDefault?: () => void) {
  if (isCapturing()) return;
  // 全局路径已经接管时不能再兜底，否则同一次按键会 toggle 两次。
  if (subGlobalRegistered) return;
  if (!matchesSubtitleHotkey(e)) return;
  preventDefault?.();
  if (focusHotkeyDown) return;
  focusHotkeyDown = true;
  hooks.toggle();
}

function handleSubtitleHotkeyKeyup(code?: string) {
  if (code === subShortcut.keyCode) focusHotkeyDown = false;
}

function onFocusHotkeyKeydown(e: KeyboardEvent) {
  handleSubtitleHotkeyKeydown(e, () => e.preventDefault());
}

function onFocusHotkeyKeyup(e: KeyboardEvent) {
  handleSubtitleHotkeyKeyup(e.code);
}

export function handleForwardedSubtitleKeydown(e: KeySig) {
  handleSubtitleHotkeyKeydown(e);
}

export function handleForwardedSubtitleKeyup(code?: string) {
  handleSubtitleHotkeyKeyup(code);
}

export function installSubtitleFocusHotkeyFallback(): () => void {
  window.addEventListener("keydown", onFocusHotkeyKeydown, true);
  window.addEventListener("keyup", onFocusHotkeyKeyup, true);
  return () => {
    window.removeEventListener("keydown", onFocusHotkeyKeydown, true);
    window.removeEventListener("keyup", onFocusHotkeyKeyup, true);
  };
}

export async function loadSubtitleShortcut() {
  try {
    const d = await cmd<{
      key_code?: string;
      ctrl?: boolean;
      shift?: boolean;
      alt?: boolean;
      meta?: boolean;
      caps_lock?: boolean;
      global_registered?: boolean;
    }>(CMD.getSubtitleShortcut);
    subShortcut = {
      keyCode: d.key_code || "",
      ctrl: !!d.ctrl,
      shift: !!d.shift,
      alt: !!d.alt,
      meta: !!d.meta,
      capsLock: !!d.caps_lock,
    };
    subGlobalRegistered = !!d.global_registered;
    updateSubtitleShortcutDisplay();
  } catch (error) {
    hooks.setStatus(t("subtitles.hotkey.loadFailed", { error: String(error) }), "err");
  }
}
