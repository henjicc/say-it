import { useEffect, useRef, useState } from "react";
import { ArrowUp } from "lucide-react";
import {
  beginShortcutCapture,
  setMainShortcut,
  setPressHoldMode,
  shortcutLabel,
  type ShortcutCombo,
} from "@/features/dictation/hotkeys";
import { PermissionCallout } from "@/features/onboarding/PermissionCallout";
import type { SetupPermissionsState } from "@/features/onboarding/permissions";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isLinux, isMacOS } from "@/lib/platform";
import { useDictationStore } from "@/store/useDictationStore";

interface KeyPreset {
  id: string;
  combo: ShortcutCombo;
  cap: string;
  isCaps?: boolean;
}

const EMPTY_MODS = { ctrl: false, shift: false, alt: false, meta: false, capsLock: false };

const MAC_KEY_PRESETS: readonly KeyPreset[] = [
  { id: "fn", combo: { keyCode: "Fn", ...EMPTY_MODS }, cap: "Fn" },
  { id: "opt-space", combo: { ...EMPTY_MODS, keyCode: "Space", alt: true }, cap: "⌥ + Space" },
  { id: "caps", combo: { keyCode: "CapsLock", ...EMPTY_MODS }, cap: "CapsLock", isCaps: true },
];

const WIN_KEY_PRESETS: readonly KeyPreset[] = [
  { id: "caps", combo: { keyCode: "CapsLock", ...EMPTY_MODS }, cap: "CapsLock", isCaps: true },
  { id: "alt-space", combo: { ...EMPTY_MODS, keyCode: "Space", alt: true }, cap: "Alt + Space" },
  { id: "ctrl-space", combo: { ...EMPTY_MODS, keyCode: "Space", ctrl: true }, cap: "Ctrl + Space" },
];

// Linux 下 CapsLock 会触发系统大写锁定，Ctrl+Space 是 fcitx5 默认切换键，均不可用。
const LINUX_KEY_PRESETS: readonly KeyPreset[] = [
  { id: "ctrl-shift-space", combo: { ...EMPTY_MODS, keyCode: "Space", ctrl: true, shift: true }, cap: "Ctrl + Shift + Space" },
  { id: "ctrl-alt-space", combo: { ...EMPTY_MODS, keyCode: "Space", ctrl: true, alt: true }, cap: "Ctrl + Alt + Space" },
  { id: "alt-space", combo: { ...EMPTY_MODS, keyCode: "Space", alt: true }, cap: "Alt + Space" },
];

const DEMO_WAVE_HEIGHTS = [8, 14, 16, 10, 15, 9];

function matchesShortcut(shortcut: ShortcutCombo, target: ShortcutCombo) {
  return (
    shortcut.keyCode === target.keyCode
    && Boolean(shortcut.ctrl) === Boolean(target.ctrl)
    && Boolean(shortcut.shift) === Boolean(target.shift)
    && Boolean(shortcut.alt) === Boolean(target.alt)
    && Boolean(shortcut.meta) === Boolean(target.meta)
    && Boolean(shortcut.capsLock) === Boolean(target.capsLock)
  );
}

/**
 * 第 6 步 · 快捷键设置 + 逼真键帽与清亮听写胶囊动态演示。
 * macOS 默认 Fn、Windows 默认 CapsLock 单击（pressHoldMode = false）；切换预设、录制自定义按键或切换触发方式时舞台实时联动。
 */
export function TriggerStep({
  permissions,
  pendingCapsLock = false,
  onPendingCapsLockChange,
  error,
}: {
  permissions: SetupPermissionsState;
  pendingCapsLock?: boolean;
  onPendingCapsLockChange?: (pending: boolean) => void;
  error: string;
}) {
  const t = useT();
  const shortcut = useDictationStore((state) => state.shortcut);
  const pressHoldMode = useDictationStore((state) => state.pressHoldMode);
  const [capturing, setCapturing] = useState(false);
  const [capturePreview, setCapturePreview] = useState("");
  const [saveError, setSaveError] = useState("");
  const [demoPhase, setDemoPhase] = useState<0 | 1 | 2 | 3>(1);
  const cancelRef = useRef<(() => void) | null>(null);

  useEffect(() => () => cancelRef.current?.(), []);

  useEffect(() => {
    const reduced = typeof window !== "undefined"
      && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (reduced) {
      setDemoPhase(2);
      return;
    }
    const timer = window.setInterval(() => {
      setDemoPhase((prev) => ((prev + 1) % 4) as 0 | 1 | 2 | 3);
    }, 1550);
    return () => window.clearInterval(timer);
  }, []);

  const presets = isMacOS ? MAC_KEY_PRESETS : isLinux ? LINUX_KEY_PRESETS : WIN_KEY_PRESETS;
  const effectiveShortcut: ShortcutCombo = pendingCapsLock
    ? { keyCode: "CapsLock", ...EMPTY_MODS }
    : shortcut;
  const activePreset = presets.find((preset) => matchesShortcut(effectiveShortcut, preset.combo));
  const defaultCap = isMacOS ? "Fn" : isLinux ? "Ctrl + Shift + Space" : "CapsLock";
  const capText = activePreset?.cap || shortcutLabel(effectiveShortcut) || defaultCap;
  const isCaps = activePreset?.isCaps || matchesShortcut(effectiveShortcut, { keyCode: "CapsLock", ...EMPTY_MODS });
  const capsHoldUnsupported = (isMacOS || isLinux) && effectiveShortcut.keyCode === "CapsLock";
  const needsInputMonitoring = permissions.needed
    && effectiveShortcut.keyCode === "CapsLock"
    && !permissions.inputMonitoringReady;

  // 授予输入监控权限并回到窗口后，自动把待生效的 CapsLock 写入后端。
  useEffect(() => {
    if (!pendingCapsLock || !permissions.inputMonitoringReady) return;
    let active = true;
    void setMainShortcut({ keyCode: "CapsLock", ...EMPTY_MODS })
      .then(() => {
        if (active) onPendingCapsLockChange?.(false);
      })
      .catch((reason) => {
        if (active) setSaveError(String(reason));
      });
    return () => { active = false; };
  }, [onPendingCapsLockChange, pendingCapsLock, permissions.inputMonitoringReady]);

  const selectShortcut = async (combo: ShortcutCombo) => {
    if (permissions.needed && combo.keyCode === "CapsLock" && !permissions.inputMonitoringReady) {
      // 后端在无输入监控时会拒绝保存并回滚快捷键；先挂起选中态以展示就地授权卡片。
      onPendingCapsLockChange?.(true);
      return;
    }
    onPendingCapsLockChange?.(false);
    await setMainShortcut(combo);
  };

  const applyPreset = async (preset: KeyPreset) => {
    cancelRef.current?.();
    setSaveError("");
    setDemoPhase(1);
    try {
      await selectShortcut(preset.combo);
    } catch (reason) {
      setSaveError(String(reason));
    }
  };

  const toggleCapture = () => {
    setSaveError("");
    if (capturing) {
      cancelRef.current?.();
      return;
    }
    setCapturing(true);
    setCapturePreview("");
    cancelRef.current = beginShortcutCapture(
      async (recorded) => {
        cancelRef.current = null;
        setCapturing(false);
        setCapturePreview("");
        setDemoPhase(1);
        try {
          await selectShortcut(recorded);
        } catch (reason) {
          setSaveError(String(reason));
        }
      },
      () => {
        cancelRef.current = null;
        setCapturing(false);
        setCapturePreview("");
      },
      (preview) => setCapturePreview(preview),
    );
  };

  const applyTriggerMode = async (hold: boolean) => {
    if (hold && capsHoldUnsupported) {
      setSaveError(t("onboarding.trigger.capsHoldUnsupported"));
      return;
    }
    setSaveError("");
    setDemoPhase(1);
    try {
      await setPressHoldMode(hold);
    } catch (reason) {
      setSaveError(String(reason));
    }
  };

  const isPressed = pressHoldMode ? (demoPhase === 1 || demoPhase === 2) : demoPhase === 1;
  const isLit = demoPhase === 1 || demoPhase === 2;
  const capsuleVisible = demoPhase === 1 || demoPhase === 2;

  const step1Text = t(pressHoldMode ? "onboarding.trigger.step1Hold" : "onboarding.trigger.step1Tap", { key: capText });
  const step2Text = t(pressHoldMode ? "onboarding.trigger.step2Hold" : "onboarding.trigger.step2Tap");
  const step3Text = t("onboarding.trigger.step3");

  return (
    <div className="space-y-4" aria-label={t("onboarding.trigger.ariaLabel")}>
      <div className="space-y-1 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
          {t("onboarding.trigger.title")}
        </h1>
        <p className="flex min-h-[24px] items-center justify-center gap-1 text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          <span>{t("onboarding.trigger.subtitleBefore")}</span>
          <span className="font-medium text-[var(--color-fg)]">{defaultCap}</span>
          <span>{t("onboarding.trigger.subtitleAfter")}</span>
        </p>
      </div>

      {/* 键帽 + 听写胶囊 + 模拟输入框直接平铺在画布上，去掉双层卡片套娃 */}
      <div className="space-y-4 py-1">
        <div
          role="img"
          aria-label={t("onboarding.trigger.demoAria", { step1: step1Text, step2: step2Text, step3: step3Text })}
          className="relative flex flex-col items-center gap-5"
        >
          {/* 模拟目标软件输入框（同心圆：外 7px = 内发送键 4px + 3px 内边距） */}
          <div className="ob-card flex h-10 w-full max-w-[440px] items-center justify-between gap-2 rounded-[7px] py-[3px] pr-[3px] pl-3.5 text-[13px]">
            <div className="truncate">
              {demoPhase === 0 || demoPhase === 1 ? (
                <span className="text-[var(--color-fg-faint)]">{t("onboarding.trigger.demoPlaceholder")}</span>
              ) : demoPhase === 2 ? (
                <span className="text-[var(--color-fg-muted)]">{t("onboarding.trigger.demoPartial")}</span>
              ) : (
                <span className="text-[var(--color-fg)]">{t("onboarding.trigger.demoFinal")}</span>
              )}
              <span className="ob-demo-caret" aria-hidden />
            </div>
            <span
              aria-hidden
              className={cn(
                "flex h-8 w-8 shrink-0 items-center justify-center rounded-[var(--radius-xs)] transition-colors",
                demoPhase === 3
                  ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                  : "bg-[var(--color-line)] text-[var(--color-fg-faint)]",
              )}
            >
              <ArrowUp className="h-3.5 w-3.5" strokeWidth={2.4} />
            </span>
          </div>

          {/* 精工动态键帽 + 听写胶囊同框联动 */}
          <div className="flex flex-wrap items-center justify-center gap-6 py-1" aria-hidden>
            <div
              onClick={() => setDemoPhase((prev) => ((prev % 3) + 1) as 1 | 2 | 3)}
              className={cn("ob-keycap cursor-pointer", isPressed && "is-pressed", isLit && "is-lit")}
            >
              {isCaps && <span className="ob-keycap-led" />}
              <span>{capText}</span>
            </div>

            <div
              className="ob-card flex h-9 items-center gap-2.5 rounded-full px-3.5 transition-all duration-200"
              style={{
                opacity: capsuleVisible ? 1 : 0.24,
                transform: capsuleVisible ? "translateY(0)" : "translateY(4px)",
              }}
            >
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-accent)]" />
              <div className="ob-demo-wave flex h-3.5 items-center gap-[3px]">
                {DEMO_WAVE_HEIGHTS.map((height, index) => (
                  <i
                    key={index}
                    style={{ height: `${height}px`, animationDelay: `${index * 110}ms` }}
                  />
                ))}
              </div>
              <span className="text-xs font-medium text-[var(--color-fg-muted)]">
                {t("onboarding.trigger.listening")}
              </span>
            </div>
          </div>
        </div>

        {/* 同步 3 步说明条 */}
        <div className="flex flex-wrap items-center justify-center gap-x-6 gap-y-2 text-xs">
          {[step1Text, step2Text, step3Text].map((label, index) => {
            const active = demoPhase === index + 1;
            return (
              <span
                key={index}
                className={cn(
                  "flex items-center gap-1.5 transition-colors",
                  active ? "font-semibold text-[var(--color-accent-text)]" : "text-[var(--color-fg-muted)]",
                )}
              >
                <b
                  className={cn(
                    "inline-flex h-4 w-4 items-center justify-center rounded-full text-[10px] font-semibold",
                    active
                      ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                      : "bg-[var(--color-line)] text-[var(--color-fg-muted)]",
                  )}
                >
                  {index + 1}
                </b>
                {label}
              </span>
            );
          })}
        </div>
      </div>

      {/* 快捷键预设 + 自定义录制 + 触发方式（平铺分隔，无外框套盒） */}
      <div className="flex flex-col gap-3.5 border-y border-[var(--color-line)] py-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <span className="text-[13px] font-medium text-[var(--color-fg)]">
            {t("onboarding.trigger.chooseKey")}
          </span>
          <div className="flex flex-wrap items-center gap-2">
            {presets.map((preset) => {
              const selected = !capturing && activePreset?.id === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => void applyPreset(preset)}
                  className={cn(
                    "h-7 cursor-pointer rounded-[5px] border px-3 font-mono text-xs transition-colors",
                    "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                    selected
                      ? "border-[var(--color-accent-control)] bg-[var(--color-accent-control)] font-medium text-[var(--color-accent-control-contrast)]"
                      : "border-[var(--color-line-strong)] bg-[var(--color-surface)] text-[var(--color-fg-muted)] hover:border-[var(--color-line-hover)] hover:text-[var(--color-fg)]",
                  )}
                >
                  {preset.cap}
                </button>
              );
            })}
            <button
              type="button"
              aria-pressed={capturing || !activePreset}
              onClick={toggleCapture}
              className={cn(
                "h-7 cursor-pointer rounded-[5px] border px-3 text-xs font-medium transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                capturing
                  ? "border-dashed border-[var(--color-accent)] bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                  : !activePreset
                    ? "border-[var(--color-accent)] bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                    : "border-[var(--color-line-strong)] bg-[var(--color-surface)] text-[var(--color-fg-muted)] hover:border-[var(--color-line-hover)] hover:text-[var(--color-fg)]",
              )}
            >
              {capturing
                ? capturePreview || t("onboarding.trigger.capturePrompt")
                : !activePreset && shortcutLabel(effectiveShortcut)
                  ? t("onboarding.trigger.rerecord", { label: shortcutLabel(effectiveShortcut) })
                  : t("onboarding.trigger.customRecord")}
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--color-line-soft)] pt-3.5">
          <span className="text-[13px] font-medium text-[var(--color-fg)]">
            {t("onboarding.trigger.modeLabel")}
          </span>
          <div role="radiogroup" aria-label={t("onboarding.trigger.modeLabel")} className="inline-flex h-[var(--control-h)] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px] text-xs">
            <button
              type="button"
              role="radio"
              aria-checked={!pressHoldMode}
              onClick={() => void applyTriggerMode(false)}
              className={cn(
                "h-full cursor-pointer rounded-[5px] border px-3 transition-colors",
                !pressHoldMode
                  ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)]"
                  : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
              )}
            >
              {t("onboarding.trigger.modeTap")}
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={pressHoldMode}
              disabled={capsHoldUnsupported && !pressHoldMode}
              title={capsHoldUnsupported ? t("onboarding.trigger.capsHoldTitle") : undefined}
              onClick={() => void applyTriggerMode(true)}
              className={cn(
                "h-full rounded-[5px] border px-3 transition-colors",
                capsHoldUnsupported && !pressHoldMode
                  ? "cursor-not-allowed border-transparent text-[var(--color-fg-faint)] opacity-55"
                  : pressHoldMode
                    ? "cursor-pointer border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)]"
                    : "cursor-pointer border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
              )}
            >
              {t("onboarding.trigger.modeHold")}
            </button>
          </div>
        </div>
      </div>

      {needsInputMonitoring && (
        <PermissionCallout
          tone="error"
          title={t("onboarding.trigger.inputMonitoring.title")}
          description={t("onboarding.trigger.inputMonitoring.desc")}
          error={permissions.errors.inputMonitoring}
          actionLabel={t("onboarding.permission.openSettings")}
          onAction={() => permissions.openSettings("inputMonitoring", "input-monitoring")}
        />
      )}

      {(saveError || error) && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {saveError || error}
        </p>
      )}
    </div>
  );
}
