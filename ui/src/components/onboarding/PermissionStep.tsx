import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { useMicLevel } from "@/features/audio/useMicLevel";
import { useSetupPermissions } from "@/features/onboarding/permissions";
import { floatingOrbWaveScale } from "@/floating-orb/interaction";
import { cn } from "@/lib/cn";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";

const WAVE_WEIGHTS = [0.42, 0.72, 0.56, 1, 0.78, 0.52, 0.64];

/**
 * 麦克风被系统拒绝（macOS 授权、Windows 隐私设置）后只能去系统设置里打开。
 * Windows 上被拒时采集照常启动、只是录到静音，所以切回窗口时要重查。
 */
function useMicPermissionDenied(startError: string) {
  const [denied, setDenied] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    setError("");
    let active = true;
    const query = () => {
      void cmd<boolean>(CMD.microphonePermissionDenied)
        .then((value) => active && setDenied(value))
        .catch((reason) => console.error("读取麦克风权限状态失败", reason));
    };
    query();
    window.addEventListener("focus", query);
    return () => {
      active = false;
      window.removeEventListener("focus", query);
    };
  }, [startError]);

  const openSettings = () => {
    setError("");
    void cmd(CMD.openPrivacySettings, { kind: "microphone" }).catch((reason) => setError(String(reason)));
  };
  return { denied, error, openSettings };
}

/**
 * 第 2 步 · 权限与目录准备（严格区分 Windows 与 macOS）：
 * - Windows：仅展示「麦克风实时测音」与「数据存放位置」；
 * - macOS：额外展示 3 张等高独立的真实系统权限卡（辅助功能、输入监控、屏幕录制）。
 */
export function PermissionStep({
  dataRoot,
  onOpenDirPicker,
}: {
  dataRoot: DataRootStatus | undefined;
  onOpenDirPicker: () => void;
}) {
  const micDeviceId = useDictPrefs((state) => state.prefs.micDeviceId);
  const { level, startError } = useMicLevel(micDeviceId, { processed: true });
  const permissions = useSetupPermissions();
  const mic = useMicPermissionDenied(startError);
  const [micHeard, setMicHeard] = useState(false);

  const fraction = floatingOrbWaveScale(level);
  useEffect(() => {
    if (!mic.denied && !startError && fraction > 0.08) {
      setMicHeard(true);
    }
  }, [fraction, mic.denied, startError]);

  const micReady = !mic.denied && !startError && micHeard;
  const activeDir = dataRoot?.configuredRoot ?? "读取中…";
  const inputMonitoringCheck = permissions.check("inputMonitoring");
  const screenRecordingCheck = permissions.check("screenRecording");

  const macPermCards = [
    {
      id: "permissions",
      title: "辅助功能",
      tag: "必选",
      desc: "把整理好的文字自动输入当前软件",
      ready: permissions.textInputReady,
      required: true,
      pending: "",
      error: permissions.errors.permissions,
      actionLabel: permissions.requesting ? "请求中…" : "授予权限",
      disabled: permissions.requesting,
      onAction: () => void permissions.requestTextInput(),
    },
    {
      id: "inputMonitoring",
      title: "输入监控",
      tag: inputMonitoringCheck ? "推荐" : "可选",
      desc: "支持使用 CapsLock 快捷键触发听写",
      ready: inputMonitoringCheck?.status === "ready",
      required: false,
      pending: inputMonitoringCheck && inputMonitoringCheck.status !== "ready"
        ? "未授权时 CapsLock 快捷键无法使用"
        : "",
      error: permissions.errors.inputMonitoring,
      actionLabel: "打开系统设置",
      disabled: false,
      onAction: () => permissions.openSettings("inputMonitoring", "input-monitoring"),
    },
    {
      id: "screenRecording",
      title: "屏幕录制",
      tag: "可选",
      desc: "参考当前窗口文字，专有名词更准",
      ready: screenRecordingCheck?.status === "ready",
      required: false,
      pending: screenRecordingCheck && screenRecordingCheck.status !== "ready"
        ? "允许后要重启说吧！才生效"
        : "",
      error: permissions.errors.screenRecording,
      actionLabel: "打开系统设置",
      disabled: false,
      onAction: () => permissions.openSettings("screenRecording", "screen-recording"),
    },
  ];

  return (
    <div className="flex min-h-full flex-col justify-center pb-4" aria-label="权限与目录准备">
      <div className="space-y-6">
        <div className="space-y-1.5 text-center">
          <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
            {permissions.needed ? "权限与目录准备" : "收音与目录准备"}
          </h1>
          <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
            {permissions.needed
              ? "先确认麦克风收音、数据存放位置与系统权限，后续可随时在设置中调整"
              : "先确认麦克风正常收音，并选择模型权重与听写记录的存放位置"}
          </p>
        </div>

        {/* 麦克风与数据目录：去掉卡片内部多余分割线，两段式舒展排版 */}
        <div className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-2">
          <div className="ob-card flex flex-col justify-between gap-4 p-4">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-baseline gap-2">
                <span className="shrink-0 text-[14px] font-semibold text-[var(--color-fg)]">麦克风</span>
                <span className="truncate text-xs text-[var(--color-fg-subtle)]">说句话确认正常收音</span>
              </div>
              {mic.denied ? (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-err)_14%,transparent)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-err)]">
                  未授权
                </span>
              ) : micReady ? (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-ok)]">
                  已就绪
                </span>
              ) : (
                <span className="shrink-0 rounded-[var(--radius-xs)] bg-[var(--color-line)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-fg-subtle)]">
                  等待收音
                </span>
              )}
            </div>

            {mic.denied ? (
              <div className="flex min-h-[28px] items-center justify-between gap-3">
                <span role="alert" className="text-xs text-[var(--color-err)]">
                  麦克风权限已被拒绝{mic.error && `：${mic.error}`}
                </span>
                <Button size="sm" variant="primary" onClick={mic.openSettings}>
                  打开系统设置
                </Button>
              </div>
            ) : (
              <div className="flex min-h-[28px] flex-col justify-center gap-1.5">
                <div className="flex items-center justify-between gap-3">
                  <div className="flex h-4 items-end gap-1.5" aria-label="麦克风实时音量">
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
                  <span className="text-xs text-[var(--color-fg-muted)]">
                    {micReady ? "收音正常" : "对着麦克风说句话"}
                  </span>
                </div>
                {startError && (
                  <p role="alert" className="text-xs text-[var(--color-err)]">
                    无法使用麦克风：{startError}
                  </p>
                )}
              </div>
            )}
          </div>

          <div className="ob-card flex flex-col justify-between gap-4 p-4">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-baseline gap-2">
                <span className="shrink-0 text-[14px] font-semibold text-[var(--color-fg)]">数据存放位置</span>
                <span className="truncate text-xs text-[var(--color-fg-subtle)]">模型权重与听写记录</span>
              </div>
              {dataRoot?.restartRequired ? (
                <span className="inline-flex shrink-0 items-center gap-2 text-xs text-[var(--color-warn)]">
                  <span>重启后生效</span>
                  <button
                    type="button"
                    onClick={() => void cmd(CMD.restartApp)}
                    className="cursor-pointer font-medium underline"
                  >
                    立即重启
                  </button>
                </span>
              ) : (
                <button
                  type="button"
                  disabled={!dataRoot}
                  onClick={onOpenDirPicker}
                  className="shrink-0 cursor-pointer text-xs font-medium text-[var(--color-accent-text)] hover:underline disabled:cursor-not-allowed disabled:opacity-45"
                >
                  更改
                </button>
              )}
            </div>

            <div className="flex min-h-[28px] items-center">
              <div className="min-w-0 truncate font-mono text-xs text-[var(--color-fg-muted)]" title={activeDir}>
                {activeDir}
              </div>
            </div>
          </div>
        </div>

        {/* macOS 系统权限：3 张独立等高卡片，标题与必选/可选标签齐平，底部操作行严格对齐 */}
        {permissions.needed && (
          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2 px-0.5">
              <div className="text-[13px] font-semibold text-[var(--color-fg)]">macOS 系统权限</div>
              <span className="text-xs text-[var(--color-fg-subtle)]">授权后回到窗口将自动刷新</span>
            </div>
            <div className="grid grid-cols-1 items-stretch gap-3.5 md:grid-cols-3">
              {macPermCards.map((item) => (
                <div
                  key={item.id}
                  className="ob-card flex flex-col justify-between gap-4 p-4"
                >
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[13.5px] font-semibold text-[var(--color-fg)]">{item.title}</span>
                      <span
                        className={cn(
                          "shrink-0 text-[11px]",
                          item.required ? "font-medium text-[var(--color-accent-text)]" : "text-[var(--color-fg-faint)]",
                        )}
                      >
                        {item.tag}
                      </span>
                    </div>
                    <p className="text-xs leading-[1.5] text-[var(--color-fg-muted)]">{item.desc}</p>
                    {item.error ? (
                      <p role="alert" className="pt-0.5 text-[11px] leading-snug text-[var(--color-err)]">
                        {item.error}
                      </p>
                    ) : (
                      !item.ready && item.pending && (
                        <p className="pt-0.5 text-[11px] leading-snug text-[var(--color-warn)]">{item.pending}</p>
                      )
                    )}
                  </div>

                  <div className="flex min-h-[28px] items-center justify-between">
                    {item.ready ? (
                      <span className="text-xs font-medium text-[var(--color-ok)]">✓ 已授权</span>
                    ) : (
                      <Button
                        size="sm"
                        variant={item.required ? "primary" : "ghost"}
                        disabled={item.disabled}
                        onClick={item.onAction}
                        className="h-7 px-3 text-xs"
                      >
                        {item.actionLabel}
                      </Button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
