import { useEffect, useRef, useState } from "react";
import { ArrowRightToLine, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { SecretInput } from "@/components/ui/SecretInput";
import { Tabs } from "@/components/ui/Tabs";
import {
  beginShortcutCapture,
  shortcutLabel,
  type ShortcutCombo,
} from "@/features/dictation/hotkeys";
import { PermissionCallout } from "@/features/onboarding/PermissionCallout";
import type { SetupPermissionsState } from "@/features/onboarding/permissions";
import {
  apiKeyUrlForBundle,
  ASSISTANT_AGENT_OPTIONS,
  ASSISTANT_CLOUD_OPTIONS,
  assistantCloudAlreadyConfigured,
  findProviderForSpec,
  resolveAssistantAgentState,
  type AssistantAgentPresetId,
  type AssistantCloudId,
  type AssistantModelSource,
} from "@/features/onboarding/setup";
import { ApiKeyLink } from "@/features/settings/apiKeyLinks";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isLinux, isMacOS } from "@/lib/platform";
import { useProviderStore, type AcpPresetStatus } from "@/store/useProviderStore";

interface AskKeyPreset {
  id: string;
  combo: ShortcutCombo;
  cap: string;
}

const EMPTY_MODS = { ctrl: false, shift: false, alt: false, meta: false, capsLock: false };

export const WIN_ASK_PRESETS: readonly AskKeyPreset[] = [
  { id: "caps-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", capsLock: true }, cap: "CapsLock + Q" },
  { id: "alt-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", alt: true }, cap: "Alt + Q" },
];

export const MAC_ASK_PRESETS: readonly AskKeyPreset[] = [
  { id: "opt-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", alt: true }, cap: "⌥ + Q" },
  { id: "ctrl-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", ctrl: true }, cap: "⌃ + Q" },
];

// Linux 下 CapsLock 是系统大写锁定键，全局快捷键不能使用 CapsLock 修饰。
export const LINUX_ASK_PRESETS: readonly AskKeyPreset[] = [
  { id: "ctrl-alt-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", ctrl: true, alt: true }, cap: "Ctrl + Alt + Q" },
  { id: "alt-q", combo: { ...EMPTY_MODS, keyCode: "KeyQ", alt: true }, cap: "Alt + Q" },
];

export function defaultAskShortcut(): ShortcutCombo {
  return (isMacOS ? MAC_ASK_PRESETS[0] : isLinux ? LINUX_ASK_PRESETS[0] : WIN_ASK_PRESETS[0]).combo;
}

const DEMO_WAVE_HEIGHTS = [8, 14, 10, 15, 9];

function matchesShortcut(a: ShortcutCombo, b: ShortcutCombo) {
  return (
    a.keyCode === b.keyCode
    && Boolean(a.ctrl) === Boolean(b.ctrl)
    && Boolean(a.shift) === Boolean(b.shift)
    && Boolean(a.alt) === Boolean(b.alt)
    && Boolean(a.meta) === Boolean(b.meta)
    && Boolean(a.capsLock) === Boolean(b.capsLock)
  );
}

/**
 * 第 7 步 · 智能助手（可选）：
 * 上半区以 1:1 微缩桌面实景演示「指屏问 → 方案四星芒气泡后台思考 → 原生回答浮窗」，
 * 下半区仅保留模型（Agent / 云端模型二选一）与快捷键两项。
 */
export function AssistantStep({
  source,
  agentId,
  cloudId,
  cloudKeys,
  shortcut,
  acpPresets,
  permissions,
  busyAction,
  error,
  onSourceChange,
  onAgentChange,
  onCloudChange,
  onCloudKeyChange,
  onShortcutChange,
  onLaunchAgentLogin,
  onRecheckAgent,
}: {
  source: AssistantModelSource;
  agentId: AssistantAgentPresetId;
  cloudId: AssistantCloudId;
  cloudKeys: Record<string, string>;
  shortcut: ShortcutCombo;
  acpPresets: readonly AcpPresetStatus[];
  permissions: SetupPermissionsState;
  busyAction: "login" | "probe" | null;
  error: string;
  onSourceChange: (next: AssistantModelSource) => void;
  onAgentChange: (id: AssistantAgentPresetId) => void;
  onCloudChange: (id: AssistantCloudId) => void;
  onCloudKeyChange: (id: AssistantCloudId, value: string) => void;
  onShortcutChange: (combo: ShortcutCombo) => void;
  onLaunchAgentLogin: () => void;
  onRecheckAgent: () => void;
}) {
  const t = useT();
  const profiles = useProviderStore((state) => state.profiles);
  const [phase, setPhase] = useState<0 | 1 | 2>(0);
  const [autoPlay, setAutoPlay] = useState(true);
  const [capturing, setCapturing] = useState(false);
  const [capturePreview, setCapturePreview] = useState("");
  const [linkError, setLinkError] = useState("");
  const cancelRef = useRef<(() => void) | null>(null);

  useEffect(() => () => cancelRef.current?.(), []);

  useEffect(() => {
    const reduced = typeof window !== "undefined"
      && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (reduced) {
      setPhase(2);
      setAutoPlay(false);
      return;
    }
    if (!autoPlay) return;
    const timer = window.setInterval(() => {
      setPhase((prev) => ((prev + 1) % 3) as 0 | 1 | 2);
    }, 2800);
    return () => window.clearInterval(timer);
  }, [autoPlay]);

  const presets = isMacOS ? MAC_ASK_PRESETS : isLinux ? LINUX_ASK_PRESETS : WIN_ASK_PRESETS;
  const activePreset = presets.find((item) => matchesShortcut(shortcut, item.combo));
  const capText = activePreset?.cap || shortcutLabel(shortcut) || presets[0].cap;

  const activeAgentOption = ASSISTANT_AGENT_OPTIONS.find((item) => item.id === agentId) ?? ASSISTANT_AGENT_OPTIONS[0];
  const activeAgentState = resolveAssistantAgentState(agentId, acpPresets, profiles);
  const activeCloudOption = ASSISTANT_CLOUD_OPTIONS.find((item) => item.id === cloudId) ?? ASSISTANT_CLOUD_OPTIONS[0];
  const activeCloudProfile = findProviderForSpec(activeCloudOption, profiles);
  const activeCloudConfigured = assistantCloudAlreadyConfigured(activeCloudOption, profiles);
  const activeCloudKeyUrl = apiKeyUrlForBundle(activeCloudOption, activeCloudOption.key, activeCloudProfile);

  const toggleCapture = () => {
    if (capturing) {
      cancelRef.current?.();
      return;
    }
    setCapturing(true);
    setCapturePreview("");
    cancelRef.current = beginShortcutCapture(
      (recorded) => {
        cancelRef.current = null;
        setCapturing(false);
        setCapturePreview("");
        setPhase(0);
        onShortcutChange(recorded);
      },
      () => {
        cancelRef.current = null;
        setCapturing(false);
        setCapturePreview("");
      },
      (preview) => setCapturePreview(preview),
    );
  };

  const phaseLabels = [
    t("onboarding.assistant.phase1"),
    t("onboarding.assistant.phase2"),
    t("onboarding.assistant.phase3"),
  ];

  return (
    <div className="space-y-4" aria-label={t("onboarding.assistant.ariaLabel")}>
      <div className="space-y-1 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
          {t("onboarding.assistant.title")}
        </h1>
        <p className="text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          {t("onboarding.assistant.subtitle")}
        </p>
      </div>

      {/* 1:1 微缩桌面实景演示画布 */}
      <div
        role="img"
        aria-label={t("onboarding.assistant.demoAria")}
        onClick={() => {
          setAutoPlay(false);
          setPhase((prev) => ((prev + 1) % 3) as 0 | 1 | 2);
        }}
        className="relative h-[220px] w-full cursor-pointer overflow-hidden rounded-[9px] border border-[var(--color-line)] bg-[var(--color-bg-stage)] p-3.5"
      >
        {/* 背景：模拟正在浏览的网页窗口 */}
        <div
          className={cn(
            "relative h-full w-[66%] overflow-hidden rounded-[7px] border border-[var(--color-line)] bg-[var(--color-surface)]",
            phase === 0 && "ob-capture-flash",
          )}
        >
          <div className="flex h-7 items-center gap-1.5 border-b border-[var(--color-line)] px-3">
            <span className="h-2 w-2 rounded-full bg-[var(--color-line-strong)]" />
            <span className="h-2 w-2 rounded-full bg-[var(--color-line-strong)]" />
            <span className="h-2 w-2 rounded-full bg-[var(--color-line-strong)]" />
            <span className="ml-2 h-2.5 w-24 rounded-[4px] bg-[var(--color-line)]" />
          </div>

          <div className={cn("space-y-2.5 p-3.5", phase === 1 && "ob-gentle-scroll")}>
            <div className="flex flex-wrap items-center gap-1 text-[13px] font-semibold text-[var(--color-fg)]">
              <span>{t("onboarding.assistant.demoTopicBefore")}</span>
              <span
                className={cn(
                  "relative inline-flex items-center rounded-[4px] px-1.5 py-0.5",
                  phase === 0
                    ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                    : "bg-[var(--color-surface-hover)] text-[var(--color-fg)]",
                )}
              >
                {t("onboarding.assistant.demoTopicTerm")}
                {phase === 0 && (
                  <span className="pointer-events-none absolute -right-3 -bottom-3 flex h-7 w-7 items-center justify-center" aria-hidden>
                    <span className="ob-cursor-halo absolute inset-0 rounded-full bg-[var(--color-accent)]" />
                    <svg viewBox="0 0 18 18" className="relative h-4 w-4 text-[var(--color-fg)]" fill="currentColor">
                      <path d="M3 2l10.5 6.8-4.5 1-2.2 4.2L3 2z" />
                    </svg>
                  </span>
                )}
              </span>
              <span>{t("onboarding.assistant.demoTopicAfter")}</span>
            </div>

            <div className="space-y-2 pt-0.5" aria-hidden>
              <div className="h-2.5 w-[90%] rounded-full bg-[var(--color-line)]" />
              <div className="h-2.5 w-[76%] rounded-full bg-[var(--color-line)] opacity-75" />
              <div className="h-2.5 w-[84%] rounded-full bg-[var(--color-line)] opacity-75" />
            </div>
            <div className="grid grid-cols-2 gap-2 pt-0.5" aria-hidden>
              <div className="h-11 rounded-[6px] bg-[var(--color-surface-hover)]" />
              <div className="h-11 rounded-[6px] bg-[var(--color-surface-hover)]" />
            </div>
          </div>
        </div>

        {/* 前景：随阶段切换的 1:1 真实原生浮层 */}
        {phase === 0 && (
          <div className="ob-card-pop absolute right-4 bottom-5 flex flex-col items-end gap-2.5" aria-hidden>
            <div className="flex h-9 items-center gap-2.5 rounded-full border border-[var(--color-accent)] bg-[var(--color-surface)] px-3.5">
              <div className="ob-demo-wave flex h-3.5 items-center gap-[3px]">
                {DEMO_WAVE_HEIGHTS.map((height, index) => (
                  <i key={index} style={{ height: `${height}px`, animationDelay: `${index * 110}ms` }} />
                ))}
              </div>
              <span className="text-xs font-medium text-[var(--color-fg)]">
                {t("onboarding.assistant.demoQuestion")}
              </span>
            </div>
            <div className="ob-keycap is-pressed !h-9 !min-w-0 !px-3.5 !text-xs">{capText}</div>
          </div>
        )}

        {phase === 1 && (
          <div className="ob-card-pop absolute top-1/2 right-4 flex -translate-y-1/2 flex-col items-end gap-1.5" aria-hidden>
            <div className="flex h-[38px] w-[180px] items-center gap-2.5 rounded-full border border-[var(--color-line-strong)] bg-[var(--color-surface)] pr-3.5 pl-[13px]">
              <svg viewBox="0 0 16 16" className="ob-spark-spin h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]" fill="currentColor">
                <path d="M8 1L9.6 6.4L15 8L9.6 9.6L8 15L6.4 9.6L1 8L6.4 6.4Z" />
              </svg>
              <span className="ob-title-breathe truncate text-xs font-normal text-[var(--color-fg)]">
                {t("onboarding.assistant.demoQuestion")}
              </span>
            </div>
            <span className="pr-2 text-[11px] text-[var(--color-fg-subtle)]">
              {t("onboarding.assistant.demoThinking")}
            </span>
          </div>
        )}

        {phase === 2 && (
          <div className="ob-card-pop absolute top-3 right-3 bottom-3 flex w-[250px] flex-col justify-between rounded-[10px] border border-[var(--color-line-strong)] bg-[var(--color-surface)] p-3" aria-hidden>
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <span className="relative flex h-3.5 w-3.5 shrink-0 items-center justify-center">
                    <span
                      className="absolute inset-0 rounded-full"
                      style={{ background: "color-mix(in srgb, var(--color-ok) 20%, transparent)" }}
                    />
                    <span className="h-2 w-2 rounded-full bg-[var(--color-ok)]" />
                  </span>
                  <span className="truncate text-xs font-semibold text-[var(--color-fg)]">
                    {t("onboarding.assistant.demoQuestion")}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-1.5 text-[var(--color-fg-subtle)]">
                  <ArrowRightToLine className="h-3.5 w-3.5" strokeWidth={1.6} />
                  <X className="h-3.5 w-3.5" strokeWidth={1.6} />
                </div>
              </div>
              <p className="text-xs leading-[1.55] text-[var(--color-fg)]">
                {t("onboarding.assistant.demoAnswer")}
              </p>
            </div>

            <div className="flex h-7 items-center justify-between rounded-[6px] border border-[var(--color-accent)] bg-[var(--color-bg)] px-2.5 text-[11px] text-[var(--color-fg-faint)]">
              <span>{t("onboarding.assistant.demoFollowUp")}</span>
              <span className="inline-flex h-4 w-4 items-center justify-center rounded-[4px] bg-[var(--color-line)] text-[10px]">↑</span>
            </div>
          </div>
        )}

        {/* 左下 3 阶段指示胶囊 */}
        <div className="absolute bottom-2.5 left-3.5 flex items-center gap-1.5">
          {phaseLabels.map((label, index) => (
            <button
              key={label}
              type="button"
              onClick={(event) => {
                event.stopPropagation();
                setAutoPlay(false);
                setPhase(index as 0 | 1 | 2);
              }}
              className={cn(
                "cursor-pointer rounded-full px-2 py-0.5 text-[11px] transition-colors",
                phase === index
                  ? "bg-[var(--color-accent-control)] font-medium text-[var(--color-accent-control-contrast)]"
                  : "border border-[var(--color-line)] bg-[var(--color-surface)] text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
              )}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {/* 两段极简平铺配置：模型二选一 + 快捷键 */}
      <div className="divide-y divide-[var(--color-line)] border-y border-[var(--color-line)]">
        {/* 1. 模型二选一 */}
        <div className="py-3">
          <div className="flex items-center justify-between gap-3">
            <span className="text-[13px] font-medium text-[var(--color-fg)]">
              {t("onboarding.assistant.modelLabel")}
            </span>
            <Tabs<AssistantModelSource>
              variant="view"
              ariaLabel={t("onboarding.assistant.modelSourceAria")}
              tabs={[
                { key: "agent", label: t("onboarding.assistant.tabAgent") },
                { key: "cloud", label: t("onboarding.assistant.tabCloud") },
              ]}
              active={source}
              onChange={(next) => {
                setLinkError("");
                onSourceChange(next);
              }}
            />
          </div>

          {source === "agent" ? (
            <div role="radiogroup" aria-label={t("onboarding.assistant.agentGroupAria")} className="mt-2.5 grid grid-cols-1 gap-2 sm:grid-cols-3">
              {ASSISTANT_AGENT_OPTIONS.map((option) => {
                const info = resolveAssistantAgentState(option.id, acpPresets, profiles);
                const selected = agentId === option.id;
                return (
                  <button
                    key={option.id}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    onClick={() => onAgentChange(option.id)}
                    className={cn(
                      "ob-card ob-card-interactive flex cursor-pointer items-center justify-between gap-2 px-3 py-2.5 text-left",
                      "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      selected && "is-selected",
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      <ProviderIcon provider={`acp:${option.id}`} className="h-4 w-4 shrink-0" />
                      <span className="truncate text-[13px] font-medium text-[var(--color-fg)]">{option.name}</span>
                    </span>
                    <span className="shrink-0 text-[11px]">
                      {info.status === "ready" ? (
                        <span className="flex items-center gap-1 text-[var(--color-ok)]">
                          <i className="h-1.5 w-1.5 rounded-full bg-[var(--color-ok)]" aria-hidden />
                          {t("onboarding.assistant.statusReady")}
                        </span>
                      ) : info.status === "detected" ? (
                        <span className="flex items-center gap-1 text-[var(--color-ok)]">
                          <i className="h-1.5 w-1.5 rounded-full bg-[var(--color-ok)]" aria-hidden />
                          {t("onboarding.assistant.statusInstalled")}
                        </span>
                      ) : info.status === "need_login" ? (
                        <span className="flex items-center gap-1 text-[var(--color-warn)]">
                          <i className="h-1.5 w-1.5 rounded-full bg-[var(--color-warn)]" aria-hidden />
                          {t("onboarding.assistant.statusNeedLogin")}
                        </span>
                      ) : (
                        <span className="text-[var(--color-fg-faint)]">
                          {t("onboarding.assistant.statusNotInstalled")}
                        </span>
                      )}
                    </span>
                  </button>
                );
              })}
            </div>
          ) : (
            <div role="radiogroup" aria-label={t("onboarding.assistant.cloudGroupAria")} className="mt-2.5 grid grid-cols-2 gap-2 sm:grid-cols-4">
              {ASSISTANT_CLOUD_OPTIONS.map((option) => {
                const selected = cloudId === option.id;
                const configured = assistantCloudAlreadyConfigured(option, profiles);
                return (
                  <button
                    key={option.id}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    onClick={() => {
                      setLinkError("");
                      onCloudChange(option.id);
                    }}
                    className={cn(
                      "ob-card ob-card-interactive flex cursor-pointer flex-col gap-0.5 px-3 py-2 text-left",
                      "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                      selected && "is-selected",
                    )}
                  >
                    <div className="flex items-center justify-between gap-1.5">
                      <span className="flex min-w-0 items-center gap-1.5">
                        <ProviderIcon provider={{ id: option.providerId, kind: option.kind }} className="h-3.5 w-3.5 shrink-0" />
                        <span className="truncate text-[12.5px] font-medium text-[var(--color-fg)]">{option.name}</span>
                      </span>
                      {configured && (
                        <i
                          className="h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--color-ok)]"
                          title={t("onboarding.plan.configured")}
                          aria-label={t("onboarding.plan.configured")}
                        />
                      )}
                    </div>
                    <span className="truncate text-[11px] text-[var(--color-fg-subtle)]">{option.modelLabel}</span>
                  </button>
                );
              })}
            </div>
          )}

          {/* 条件单行提示/输入槽：已就绪时完全不占位 */}
          {source === "agent" && activeAgentState.status === "need_login" && (
            <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-[var(--color-line)] bg-[color-mix(in_srgb,var(--color-warn)_8%,var(--color-surface))] px-3 py-2 text-xs">
              <span className="text-[var(--color-fg)]">
                {t("onboarding.assistant.needLoginHint", { name: activeAgentOption.name })}
              </span>
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="primary"
                  disabled={busyAction !== null}
                  onClick={onLaunchAgentLogin}
                >
                  {busyAction === "login"
                    ? t("onboarding.assistant.openingLogin")
                    : t("onboarding.assistant.loginButton")}
                </Button>
                <Button
                  size="sm"
                  disabled={busyAction !== null}
                  onClick={onRecheckAgent}
                >
                  {busyAction === "probe"
                    ? t("onboarding.assistant.rechecking")
                    : t("onboarding.assistant.recheckButton")}
                </Button>
              </div>
            </div>
          )}

          {source === "agent" && activeAgentState.status === "not_installed" && (
            <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2 text-xs">
              <span className="min-w-0 flex-1 text-[var(--color-fg-muted)]">
                {activeAgentState.preset?.missingHint
                  || t("onboarding.assistant.notInstalledHint", { name: activeAgentOption.name })}
              </span>
              <Button
                size="sm"
                disabled={busyAction !== null}
                onClick={onRecheckAgent}
              >
                {busyAction === "probe"
                  ? t("onboarding.assistant.rechecking")
                  : t("onboarding.assistant.recheckButton")}
              </Button>
            </div>
          )}

          {source === "cloud" && !activeCloudConfigured && (
            <div className="mt-2.5 flex items-center gap-2.5">
              <div className="min-w-0 flex-1">
                <SecretInput
                  aria-label={`${activeCloudOption.name} ${activeCloudOption.key.label}`}
                  draftValue={cloudKeys[activeCloudOption.id] ?? ""}
                  hasStoredValue={false}
                  placeholder={t("onboarding.plan.keyPlaceholder", {
                    label: activeCloudOption.key.label,
                    placeholder: activeCloudOption.key.placeholder,
                  })}
                  onDraftChange={(value) => onCloudKeyChange(activeCloudOption.id, value)}
                />
              </div>
              {activeCloudKeyUrl && (
                <ApiKeyLink
                  url={activeCloudKeyUrl}
                  label={t("onboarding.plan.getKeyShort")}
                  onError={setLinkError}
                />
              )}
            </div>
          )}
        </div>

        {/* 2. 快捷键 */}
        <div className="flex flex-wrap items-center justify-between gap-3 py-2.5">
          <span className="text-[13px] font-medium text-[var(--color-fg)]">
            {t("onboarding.assistant.shortcutLabel")}
          </span>
          <div className="flex flex-wrap items-center gap-1.5">
            {presets.map((preset) => {
              const selected = !capturing && activePreset?.id === preset.id;
              return (
                <button
                  key={preset.id}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => {
                    cancelRef.current?.();
                    setPhase(0);
                    onShortcutChange(preset.combo);
                  }}
                  className={cn(
                    "h-7 cursor-pointer rounded-[5px] border px-2.5 font-mono text-xs transition-colors",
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
                "h-7 cursor-pointer rounded-[5px] border px-2.5 text-xs font-medium transition-colors",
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
                : !activePreset && shortcutLabel(shortcut)
                  ? shortcutLabel(shortcut)
                  : t("onboarding.assistant.recordShortcut")}
            </button>
          </div>
        </div>
      </div>

      {permissions.needed && !permissions.screenRecordingReady && (
        <PermissionCallout
          tone="warn"
          title={t("onboarding.assistant.screenRecording.title")}
          description={t("onboarding.assistant.screenRecording.desc")}
          error={permissions.errors.screenRecording}
          actionLabel={t("onboarding.permission.openSettings")}
          onAction={() => permissions.openSettings("screenRecording", "screen-recording")}
        />
      )}

      {(error || linkError) && (
        <p role="alert" className="text-center text-xs text-[var(--color-err)]">
          {error || linkError}
        </p>
      )}
    </div>
  );
}
