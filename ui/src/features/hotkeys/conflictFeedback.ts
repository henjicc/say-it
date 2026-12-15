import { create } from "zustand";
import { t } from "@/i18n";

const SHORTCUT_CONFLICT_PREFIXES = ["快捷键冲突：", "快捷鍵衝突：", "Shortcut conflict: "] as const;

interface ShortcutConflictState {
  message: string | null;
  show: (message: string) => void;
  close: () => void;
}

export const useShortcutConflictStore = create<ShortcutConflictState>((set) => ({
  message: null,
  show: (message) => set({ message }),
  close: () => set({ message: null }),
}));

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error || t("common.error.unknown"));
}

function matchConflictPrefix(text: string): { index: number; length: number } | null {
  for (const prefix of SHORTCUT_CONFLICT_PREFIXES) {
    const index = text.indexOf(prefix);
    if (index >= 0) return { index, length: prefix.length };
  }
  return null;
}

export function isShortcutConflictError(error: unknown): boolean {
  return matchConflictPrefix(errorText(error)) !== null;
}

/** 仅接管后端明确标记的快捷键冲突，其他保存错误仍由原页面展示。 */
export function reportShortcutConflict(error: unknown): boolean {
  const text = errorText(error);
  const match = matchConflictPrefix(text);
  if (!match) return false;
  const message = text.slice(match.index + match.length).trim();
  useShortcutConflictStore.getState().show(message || t("common.shortcutConflict.defaultMessage"));
  return true;
}
