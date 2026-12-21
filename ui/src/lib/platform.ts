import { t } from "@/i18n";

const userAgent = navigator.userAgent;

export const isMacOS = userAgent.includes("Macintosh");
export const isWindows = userAgent.includes("Windows");
export const isLinux = userAgent.includes("Linux");
export const defaultSubtitleFontFamily = isMacOS
  ? "PingFang SC"
  : isLinux
    ? "Noto Sans CJK SC"
    : "Microsoft YaHei";

export function subtitleFontStack(fontFamily?: string) {
  const selected = (fontFamily || defaultSubtitleFontFamily)
    .replaceAll("\\", "\\\\")
    .replaceAll('"', '\\"');
  return `"${selected}", "PingFang SC", "Noto Sans CJK SC", "Microsoft YaHei", sans-serif`;
}

export const defaultOcrModelId = "local-ppocr-v6-tiny";
export const defaultOcrOption = {
  value: defaultOcrModelId,
  get label() {
    return t("common.platform.defaultOcrLabel");
  },
  providerId: "local-ppocr",
  remote: false,
};
export const contextDebugShortcutLabel = isMacOS ? "⌃ + ⇧ + F8" : "Ctrl + Shift + F8";
export function getContextDebugShortcutHint(): string {
  return isMacOS ? t("common.platform.contextDebugShortcutHintMac") : "";
}

export const shortcutModifierLabels = isMacOS
  ? { ctrl: "⌃", alt: "⌥", shift: "⇧", meta: "⌘" }
  : { ctrl: "Ctrl", alt: "Alt", shift: "Shift", meta: isLinux ? "Super" : "Win" };
