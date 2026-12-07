import { useEffect, useRef, useState } from "react";
import { ArrowUp, Check } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Pill } from "@/components/ui/Pill";
import {
  beginShortcutCapture,
  setMainShortcut,
  setPressHoldMode,
  shortcutLabel,
  type ShortcutCombo,
} from "@/features/dictation/hotkeys";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useDictationStore } from "@/store/useDictationStore";
import {
  formatImeBytes,
  formatImeError,
  isImeBusyPhase,
  retainImeEventSubscription,
  useImeStore,
} from "@/store/useImeStore";

interface KeyPreset {
  id: string;
  combo: ShortcutCombo;
  cap: string;
  isCaps?: boolean;
}

const EMPTY_MODS = { ctrl: false, shift: false, alt: false, meta: false, capsLock: false };

const MAC_KEY_PRESETS: readonly KeyPreset[] = [
  { id: "caps", combo: { keyCode: "CapsLock", ...EMPTY_MODS }, cap: "CapsLock", isCaps: true },
  { id: "fn", combo: { keyCode: "Fn", ...EMPTY_MODS }, cap: "Fn" },
  { id: "opt-space", combo: { ...EMPTY_MODS, keyCode: "Space", alt: true }, cap: "⌥ + Space" },
];

const WIN_KEY_PRESETS: readonly KeyPreset[] = [
  { id: "caps", combo: { keyCode: "CapsLock", ...EMPTY_MODS }, cap: "CapsLock", isCaps: true },
  { id: "alt-space", combo: { ...EMPTY_MODS, keyCode: "Space", alt: true }, cap: "Alt + Space" },
  { id: "ctrl-space", combo: { ...EMPTY_MODS, keyCode: "Space", ctrl: true }, cap: "Ctrl + Space" },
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
 * 第 4 步 · 快捷键设置 + 逼真键帽与清亮听写胶囊动态演示。
 * 默认 CapsLock 单击（pressHoldMode = false）；切换预设、录制自定义按键或切换触发方式时舞台实时联动。
 */
export function TriggerStep({ error }: { error: string }) {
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

  const presets = isMacOS ? MAC_KEY_PRESETS : WIN_KEY_PRESETS;
  const activePreset = presets.find((preset) => matchesShortcut(shortcut, preset.combo));
  const capText = activePreset?.cap || shortcutLabel(shortcut) || "CapsLock";
  const isCaps = activePreset?.isCaps || matchesShortcut(shortcut, { keyCode: "CapsLock", ...EMPTY_MODS });
  const capsHoldUnsupported = isMacOS && shortcut.keyCode === "CapsLock";

  const applyPreset = async (preset: KeyPreset) => {
    cancelRef.current?.();
    setSaveError("");
    setDemoPhase(1);
    try {
      await setMainShortcut(preset.combo);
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
          await setMainShortcut(recorded);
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
      setSaveError("macOS 的 Caps Lock 仅支持按一下开关模式，如需按住说话请改用 Fn 或 ⌥ + Space");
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

  const step1Text = `${pressHoldMode ? "按住" : "按一下"} ${capText}`;
  const step2Text = pressHoldMode ? "说话，松开结束" : "说话，再按一下结束";

  return (
    <div className="space-y-4" aria-label="设置唤起快捷键">
      <div className="space-y-1 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">设置你的唤起快捷键</h1>
        <p className="flex min-h-[24px] items-center justify-center gap-1 text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          <span>默认单击</span>
          <span className="font-medium text-[var(--color-fg)]">CapsLock</span>
          <span>即可开始说话，也可随时录成其他键。</span>
        </p>
      </div>

      {/* 键帽 + 听写胶囊 + 模拟输入框直接平铺在画布上，去掉双层卡片套娃 */}
      <div className="space-y-4 py-1">
        <div
          role="img"
          aria-label={`${step1Text}，${step2Text}，文字直接输入`}
          className="relative flex flex-col items-center gap-5"
        >
          {/* 模拟目标软件输入框（同心圆：外 7px = 内发送键 4px + 3px 内边距） */}
          <div className="ob-card flex h-10 w-full max-w-[440px] items-center justify-between gap-2 rounded-[7px] py-[3px] pr-[3px] pl-3.5 text-[13px]">
            <div className="truncate">
              {demoPhase === 0 || demoPhase === 1 ? (
                <span className="text-[var(--color-fg-faint)]">光标所在输入框…</span>
              ) : demoPhase === 2 ? (
                <span className="text-[var(--color-fg-muted)]">下午三点开会，记得带…</span>
              ) : (
                <span className="text-[var(--color-fg)]">下午三点开会，记得带周报。</span>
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
              <span className="text-xs font-medium text-[var(--color-fg-muted)]">聆听中</span>
            </div>
          </div>
        </div>

        {/* 同步 3 步说明条 */}
        <div className="flex flex-wrap items-center justify-center gap-x-6 gap-y-2 text-xs">
          {[step1Text, step2Text, "文字直接输入"].map((label, index) => {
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
          <span className="text-[13px] font-medium text-[var(--color-fg)]">选择或自定义按键</span>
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
                ? capturePreview || "按下按键…（Esc 取消）"
                : !activePreset && shortcutLabel(shortcut)
                  ? `${shortcutLabel(shortcut)}（重录）`
                  : "自定义录制"}
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--color-line-soft)] pt-3.5">
          <span className="text-[13px] font-medium text-[var(--color-fg)]">触发方式</span>
          <div role="radiogroup" aria-label="触发方式" className="inline-flex h-[var(--control-h)] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px] text-xs">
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
              按一下
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={pressHoldMode}
              disabled={capsHoldUnsupported && !pressHoldMode}
              title={capsHoldUnsupported ? "macOS 的 Caps Lock 仅支持按一下开关模式" : undefined}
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
              按住说话
            </button>
          </div>
        </div>
      </div>

      {!isMacOS && <OnboardingImeCard />}

      {(saveError || error) && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {saveError || error}
        </p>
      )}
    </div>
  );
}

/** 引导末尾默认关闭的可选输入法体验卡：不阻塞完成引导，取消 UAC 或失败可一键退回。 */
function OnboardingImeCard() {
  const status = useImeStore((s) => s.status);
  const busyAction = useImeStore((s) => s.busyAction);
  const actionError = useImeStore((s) => s.actionError);
  const refresh = useImeStore((s) => s.refresh);
  const enable = useImeStore((s) => s.enable);
  const clearError = useImeStore((s) => s.clearError);
  const [dismissedError, setDismissedError] = useState(false);

  useEffect(() => {
    const release = retainImeEventSubscription();
    void refresh();
    return release;
  }, [refresh]);

  if (status && (!status.supported || status.phase === "unsupported")) {
    return null;
  }

  const enabled = Boolean(status?.enabled && status.phase === "ready");
  const busy = busyAction === "enabling" || isImeBusyPhase(status?.phase);
  const progress = status?.downloadProgress;
  const percent = progress && progress.totalBytes > 0
    ? Math.min(100, Math.round((progress.downloadedBytes / progress.totalBytes) * 100))
    : null;
  const rawError = actionError || formatImeError(status?.lastError, status?.enabled ? "disable" : "enable");
  const visibleError = dismissedError ? "" : rawError;
  const canEnable = Boolean(status && status.supported && status.phase !== "unsupported");

  const handleEnable = async () => {
    setDismissedError(false);
    await enable();
  };

  const handleDismiss = () => {
    setDismissedError(true);
    clearError();
  };

  return (
    <section
      aria-label="可选启用说吧输入法"
      className="ob-card px-4 py-3"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-0.5">
          <div className="flex items-center gap-2">
            <span className="text-[13px] font-medium text-[var(--color-fg)]">想顺便试试说吧输入法？</span>
            <Pill className="px-1.5 py-0 text-[11px]">可选 · Beta</Pill>
          </div>
          <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
            看懂屏幕优先出专词，语音听写原生流式上屏不占剪贴板；默认关闭，可随时在设置中开启。
          </p>
        </div>

        <div className="flex flex-none items-center gap-2">
          {enabled ? (
            <span
              role="status"
              className="inline-flex items-center gap-1 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] px-2 py-1 text-xs font-medium text-[var(--color-ok)]"
            >
              <Check className="h-3.5 w-3.5" strokeWidth={2.2} aria-hidden />
              已启用
            </span>
          ) : (
            <>
              {visibleError && !busy && (
                <Button size="sm" variant="text" onClick={handleDismiss}>
                  稍后再说
                </Button>
              )}
              <Button
                size="sm"
                variant="ghost"
                disabled={busy || !canEnable}
                onClick={() => void handleEnable()}
              >
                {busy ? "启用中…" : visibleError ? "重试启用" : "立即启用"}
              </Button>
            </>
          )}
        </div>
      </div>

      {busy && (
        <div role="status" aria-live="polite" className="mt-2.5 space-y-1.5 border-t border-[var(--color-line-soft)] pt-2.5 text-xs text-[var(--color-fg-subtle)]">
          {status?.phase === "downloading" ? (
            <>
              <div className="flex items-center justify-between gap-2">
                <span className="truncate">
                  {progress && progress.totalBytes > 0
                    ? `正在下载 ${progress.filename}（${formatImeBytes(progress.downloadedBytes)} / ${formatImeBytes(progress.totalBytes)}）`
                    : "正在下载输入法组件与词库…"}
                </span>
                {percent !== null && <span className="shrink-0 tabular-nums">{percent}%</span>}
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
                <div
                  className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
                  style={{ width: `${percent ?? 12}%` }}
                />
              </div>
              <p>下载完成后将弹出一次 Windows 管理员授权窗口，取消授权不会影响进入主界面。</p>
            </>
          ) : status?.phase === "registering" ? (
            <p>请在弹出的 Windows 管理员授权窗口中点击「是」完成系统输入法注册，取消不会影响进入主界面。</p>
          ) : (
            <p>正在初始化拼音词库引擎，马上就绪…</p>
          )}
        </div>
      )}

      {!busy && visibleError && (
        <p role="alert" className="mt-2 border-t border-[var(--color-line-soft)] pt-2 text-xs text-[var(--color-err)]">
          {visibleError}
        </p>
      )}
    </section>
  );
}
