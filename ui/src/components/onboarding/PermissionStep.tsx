import { useEffect, useState } from "react";
import { CheckCircle2, Folder, ShieldAlert } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { MicDeviceSelect, useMicPermissionDenied } from "@/features/audio/MicControls";
import { useMicLevel } from "@/features/audio/useMicLevel";
import type { SetupPermissionsState } from "@/features/onboarding/permissions";
import { floatingOrbWaveScale } from "@/floating-orb/interaction";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";

const WAVE_WEIGHTS = [0.42, 0.72, 0.56, 1, 0.78, 0.52, 0.64];

/**
 * 第 2 步 · 基础准备（严格区分 Windows 与 macOS）：
 * - Windows：展示「麦克风选择与实时测音」与「数据存放位置」两张严格等高三段式卡片；
 * - macOS：仅在此处强制完成基础语音输入必需的「辅助功能」授权；
 *   「输入监控」与「屏幕录制」按需拆至对应功能步骤（快捷键 / 看屏识词 / 看屏提问）。
 */
export function PermissionStep({
  dataRoot,
  permissions,
  onOpenDirPicker,
  onMicBlockedChange,
}: {
  dataRoot: DataRootStatus | undefined;
  permissions: SetupPermissionsState;
  onOpenDirPicker: () => void;
  onMicBlockedChange?: (blocked: boolean) => void;
}) {
  const t = useT();
  const micDeviceId = useDictPrefs((state) => state.prefs.micDeviceId);
  const { level, startError } = useMicLevel(micDeviceId, { processed: true });
  const mic = useMicPermissionDenied(startError);
  // 记录已确认收到声音的设备名：切换麦克风后自动回到「等待收音」，重新验证新设备。
  const [heardDevice, setHeardDevice] = useState<string | null>(null);

  // 仅当系统明确拒绝麦克风权限时阻断继续；无物理麦设备或临时占用只提示不卡死（如仅使用转写/字幕的桌面主机）。
  const micBlocked = mic.denied;
  useEffect(() => {
    onMicBlockedChange?.(micBlocked);
  }, [micBlocked, onMicBlockedChange]);
  useEffect(() => () => onMicBlockedChange?.(false), [onMicBlockedChange]);

  const fraction = floatingOrbWaveScale(level);
  useEffect(() => {
    if (!mic.denied && !startError && fraction > 0.08) {
      setHeardDevice(micDeviceId);
    }
  }, [fraction, mic.denied, micDeviceId, startError]);

  const micReady = !mic.denied && !startError && heardDevice === micDeviceId;
  const activeDir = dataRoot?.configuredRoot ?? t("onboarding.permission.loadingDir");

  const micDeniedText = mic.error
    ? t("onboarding.permission.mic.deniedMsgWithError", { error: mic.error })
    : t("onboarding.permission.mic.deniedMsg");

  return (
    <div className="flex min-h-full flex-col justify-center pb-4" aria-label={t("onboarding.permission.ariaLabel")}>
      <div className="space-y-6">
        <div className="space-y-1.5 text-center">
          <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
            {permissions.needed ? t("onboarding.permission.titleMac") : t("onboarding.permission.titleWin")}
          </h1>
          <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
            {permissions.needed
              ? t("onboarding.permission.subtitleMac")
              : t("onboarding.permission.subtitleWin")}
          </p>
        </div>

        {/* 麦克风与数据目录：左右两卡采用「顶行标题/徽章 → 30px 控件槽 → 20px 状态说明」三段镜像结构，确保高度与基线始终一致 */}
        <div className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-2">
          <div className="ob-card flex flex-col justify-between gap-3 p-4">
            <div className="flex h-5 items-center justify-between gap-2">
              <span className="shrink-0 text-[14px] font-semibold text-[var(--color-fg)]">
                {t("onboarding.permission.mic.title")}
              </span>
              {mic.denied ? (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-err)_14%,transparent)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-err)]">
                  {t("onboarding.permission.mic.denied")}
                </span>
              ) : micReady ? (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-ok)]">
                  {t("onboarding.permission.mic.ready")}
                </span>
              ) : (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[var(--color-line)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-fg-subtle)]">
                  {t("onboarding.permission.mic.waiting")}
                </span>
              )}
            </div>

            <div className="flex h-[var(--control-h)] items-center">
              <MicDeviceSelect ariaLabel={t("onboarding.permission.mic.title")} onChangeDevice={() => setHeardDevice(null)} />
            </div>

            {mic.denied ? (
              <div className="flex h-5 items-center justify-between gap-3">
                <span
                  role="alert"
                  className="min-w-0 truncate text-xs text-[var(--color-err)]"
                  title={micDeniedText}
                >
                  {micDeniedText}
                </span>
                <button
                  type="button"
                  onClick={mic.openSettings}
                  className="shrink-0 cursor-pointer text-xs font-medium text-[var(--color-accent-text)] hover:underline"
                >
                  {t("onboarding.permission.openSettings")}
                </button>
              </div>
            ) : startError ? (
              <div className="flex h-5 items-center">
                <span
                  role="alert"
                  className="min-w-0 truncate text-xs text-[var(--color-err)]"
                  title={t("onboarding.permission.mic.error", { error: startError })}
                >
                  {t("onboarding.permission.mic.error", { error: startError })}
                </span>
              </div>
            ) : (
              <div className="flex h-5 items-center justify-between gap-3">
                <div className="flex h-4 items-end gap-1.5" aria-label={t("onboarding.permission.mic.levelLabel")}>
                  {WAVE_WEIGHTS.map((weight, index) => {
                    const pct = Math.max(18, Math.min(100, Math.round(18 + fraction * 82 * weight)));
                    return (
                      <span
                        key={index}
                        className="ob-mic-bar w-[3px] rounded-full bg-[var(--color-accent)]"
                        style={{ height: `${pct}%` }}
                      />
                    );
                  })}
                </div>
                <span
                  className={cn(
                    "shrink-0 text-xs",
                    micReady ? "font-medium text-[var(--color-ok)]" : "text-[var(--color-fg-muted)]",
                  )}
                >
                  {micReady ? t("onboarding.permission.mic.working") : t("onboarding.permission.mic.prompt")}
                </span>
              </div>
            )}
          </div>

          <div className="ob-card flex flex-col justify-between gap-3 p-4">
            <div className="flex h-5 items-center justify-between gap-2">
              <span className="shrink-0 text-[14px] font-semibold text-[var(--color-fg)]">
                {t("onboarding.permission.dataDir.title")}
              </span>
              {dataRoot?.restartRequired ? (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-warn)]">
                  {t("onboarding.permission.dataDir.restartPending")}
                </span>
              ) : (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[var(--color-line)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-fg-subtle)]">
                  {dataRoot?.isCustom
                    ? t("onboarding.permission.dataDir.custom")
                    : t("onboarding.permission.dataDir.default")}
                </span>
              )}
            </div>

            <div className="flex h-[var(--control-h)] items-center gap-2">
              <div
                className="flex h-[var(--control-h)] min-w-0 flex-1 items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-bg-stage)] px-2.5"
                title={activeDir}
              >
                <Folder className="h-3.5 w-3.5 shrink-0 text-[var(--color-fg-subtle)]" strokeWidth={1.75} aria-hidden />
                <span className="min-w-0 truncate font-mono text-xs text-[var(--color-fg-muted)]">
                  {activeDir}
                </span>
              </div>
              {dataRoot?.restartRequired ? (
                <Button
                  onClick={() => void cmd(CMD.restartApp)}
                  className="shrink-0 px-2.5 text-xs text-[var(--color-warn)]"
                >
                  {t("onboarding.permission.dataDir.restartNow")}
                </Button>
              ) : (
                <Button
                  disabled={!dataRoot}
                  onClick={onOpenDirPicker}
                  className="shrink-0 px-2.5 text-xs"
                >
                  {t("onboarding.permission.dataDir.change")}
                </Button>
              )}
            </div>

            <div className="flex h-5 items-center">
              <span
                className={cn(
                  "min-w-0 truncate text-xs",
                  dataRoot?.restartRequired ? "text-[var(--color-warn)]" : "text-[var(--color-fg-subtle)]",
                )}
              >
                {dataRoot?.restartRequired
                  ? t("onboarding.permission.dataDir.restartHint")
                  : t("onboarding.permission.dataDir.hint")}
              </span>
            </div>
          </div>
        </div>

        {/* macOS 必选系统权限：此处仅要求基础语音输入上屏必需的「辅助功能」权限，未授权将拦截下一步 */}
        {permissions.needed && (
          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2 px-0.5">
              <div className="text-[13px] font-semibold text-[var(--color-fg)]">
                {t("onboarding.permission.macTitle")}
              </div>
              <span className="text-xs text-[var(--color-fg-subtle)]">
                {t("onboarding.permission.macAutoRefresh")}
              </span>
            </div>
            <div
              className={cn(
                "ob-card flex flex-col justify-between gap-4 p-4 sm:flex-row sm:items-center",
                !permissions.textInputReady
                  && "border-[color-mix(in_srgb,var(--color-accent)_40%,transparent)]",
              )}
            >
              <div className="flex min-w-0 items-start gap-3">
                {permissions.textInputReady ? (
                  <CheckCircle2
                    aria-hidden
                    className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-ok)]"
                    strokeWidth={1.8}
                  />
                ) : (
                  <ShieldAlert
                    aria-hidden
                    className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent-text)]"
                    strokeWidth={1.8}
                  />
                )}
                <div className="min-w-0 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-[14px] font-semibold text-[var(--color-fg)]">
                      {t("onboarding.permission.accessibility.title")}
                    </span>
                    <span className="rounded-[var(--radius-xs)] bg-[var(--accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-accent-text)]">
                      {t("onboarding.permission.tag.required")}
                    </span>
                  </div>
                  <p className="text-xs leading-[1.55] text-[var(--color-fg-muted)]">
                    {t("onboarding.permission.accessibility.descRequired")}
                  </p>
                  {permissions.errors.permissions && (
                    <p role="alert" className="pt-0.5 text-[11px] leading-snug text-[var(--color-err)]">
                      {permissions.errors.permissions}
                    </p>
                  )}
                </div>
              </div>

              <div className="flex shrink-0 items-center">
                {permissions.textInputReady ? (
                  <span className="text-xs font-medium text-[var(--color-ok)]">
                    {t("onboarding.permission.granted")}
                  </span>
                ) : (
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={permissions.requesting}
                    onClick={() => void permissions.requestTextInput()}
                  >
                    {permissions.requesting
                      ? t("onboarding.permission.requesting")
                      : t("onboarding.permission.grant")}
                  </Button>
                )}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
