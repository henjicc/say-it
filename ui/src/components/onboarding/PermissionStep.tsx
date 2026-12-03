import { useEffect, useState } from "react";
import { Cpu, Folder, Layers, LayoutGrid, Mic } from "lucide-react";
import { AppMark } from "@/components/shell/AppMark";
import { Button } from "@/components/ui/Button";
import { useMicLevel } from "@/features/audio/useMicLevel";
import { useSetupPermissions } from "@/features/onboarding/permissions";
import { floatingOrbWaveScale } from "@/floating-orb/interaction";
import { cn } from "@/lib/cn";
import { CMD, cmd, type DataRootStatus } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";

const WAVE_WEIGHTS = [0.42, 0.72, 0.56, 1, 0.78, 0.52, 0.64];

const PRODUCT_HIGHLIGHTS = [
  {
    id: "exclusive-model",
    title: "独家本地模型",
    desc: (
      <>
        基于 Qwen 专项训练的 <span className="whitespace-nowrap">SayIt-Polish</span>，实现完全免费离线的语音识别润色优化
      </>
    ),
    icon: Cpu,
  },
  {
    id: "all-in-one",
    title: "功能一站配齐",
    desc: "听写输入、实时字幕、录音转写、翻译、选区改写与语音问答全覆盖",
    icon: LayoutGrid,
  },
  {
    id: "flexible-combo",
    title: "本地云端自由组合",
    desc: "离线引擎与主流云端服务随意混搭，不绑死单一厂商",
    icon: Layers,
  },
] as const;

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
 * 第 1 步 · 权限与目录准备（严格区分 Windows 与 macOS）：
 * - Windows：仅展示「麦克风实时测音」与「数据存放位置」；
 * - macOS：额外展示 3 项真实系统权限（辅助功能、输入监控、屏幕录制可选）。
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

  const macPermCards = [
    {
      id: "permissions",
      title: "辅助功能",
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
      desc: "支持使用 CapsLock 快捷键触发听写",
      ready: permissions.check("inputMonitoring")?.status === "ready",
      required: true,
      pending: permissions.check("inputMonitoring") && permissions.check("inputMonitoring")?.status !== "ready"
        ? "未授权时 CapsLock 快捷键无法使用"
        : "",
      error: permissions.errors.inputMonitoring,
      actionLabel: "打开系统设置",
      disabled: false,
      onAction: () => permissions.openSettings("inputMonitoring", "input-monitoring"),
    },
    {
      id: "screenRecording",
      title: "屏幕录制（可选）",
      desc: "参考当前窗口文字，专有名词更准",
      ready: permissions.check("screenRecording")?.status === "ready",
      required: false,
      pending: permissions.check("screenRecording") && permissions.check("screenRecording")?.status !== "ready"
        ? "允许后要重启说吧！才生效"
        : "",
      error: permissions.errors.screenRecording,
      actionLabel: "打开系统设置",
      disabled: false,
      onAction: () => permissions.openSettings("screenRecording", "screen-recording"),
    },
  ];

  return (
    <div className={cn(permissions.needed ? "space-y-4" : "space-y-6")} aria-label="权限与目录准备">
      <div className="space-y-1.5 text-center">
        <div className="mb-2.5 flex justify-center">
          <AppMark size="lg" />
        </div>
        <h1 className="text-[23px] leading-[1.28] font-semibold tracking-tight text-[var(--color-fg)]">
          你好，欢迎使用说吧！
        </h1>
        <p className="flex min-h-[22px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          {permissions.needed
            ? "沉稳、精准的桌面语音工作台，先完成基础权限与目录设置即可开始"
            : "沉稳、精准的桌面语音工作台，先确认麦克风与文件存放位置即可开始"}
        </p>
      </div>

      {/* 去卡片化开放三栏：零边框、零底色直接呼吸在纯底色画布上，与下方实体准备卡拉开层次 */}
      <div
        aria-label="核心特性"
        className="grid grid-cols-1 gap-x-6 gap-y-4 px-1 md:grid-cols-3"
      >
        {PRODUCT_HIGHLIGHTS.map((item) => {
          const Icon = item.icon;
          return (
            <div key={item.id} className="space-y-1.5">
              <div className="flex items-center gap-2">
                <Icon
                  className="h-[17px] w-[17px] shrink-0 text-[var(--color-accent-text)]"
                  strokeWidth={1.75}
                  aria-hidden
                />
                <span className="text-[14px] font-semibold text-[var(--color-fg)]">{item.title}</span>
              </div>
              <p className="pl-[25px] text-[12.5px] leading-[1.6] text-[var(--color-fg-muted)]">{item.desc}</p>
            </div>
          );
        })}
      </div>

      <div className="grid grid-cols-1 items-stretch gap-4 border-t border-[var(--color-line)] pt-5 md:grid-cols-2">
        {/* 麦克风实时测音面板（单层去套娃） */}
        <div className="flex flex-col justify-between gap-4 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-5">
          <div className="flex items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[var(--radius-sm)] bg-[var(--accent-soft)] text-[var(--color-accent-text)]">
                <Mic className="h-[18px] w-[18px]" aria-hidden />
              </div>
              <div>
                <div className="text-[14.5px] font-semibold text-[var(--color-fg)]">麦克风</div>
                <div className="text-xs text-[var(--color-fg-muted)]">说句话确认正常收音</div>
              </div>
            </div>
            {mic.denied ? (
              <span className="rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-err)_12%,transparent)] px-2 py-0.5 text-xs font-medium text-[var(--color-err)]">
                未授权
              </span>
            ) : micReady ? (
              <span className="rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-ok)_12%,transparent)] px-2 py-0.5 text-xs font-medium text-[var(--color-ok)]">
                已就绪
              </span>
            ) : (
              <span className="px-2 py-0.5 text-xs text-[var(--color-fg-faint)]">等待收音</span>
            )}
          </div>

          {mic.denied ? (
            <div className="flex min-h-[34px] items-center justify-between gap-3 border-t border-[var(--color-line)] pt-3.5">
              <span role="alert" className="text-xs text-[var(--color-err)]">
                麦克风权限已被拒绝{mic.error && `：${mic.error}`}
              </span>
              <Button size="sm" variant="primary" onClick={mic.openSettings}>
                打开系统设置
              </Button>
            </div>
          ) : (
            <div className="flex min-h-[34px] flex-col justify-center space-y-2 border-t border-[var(--color-line)] pt-3.5">
              <div className="flex items-center justify-between gap-3">
                <div className="flex h-5 items-end gap-1.5" aria-label="麦克风实时音量">
                  {WAVE_WEIGHTS.map((weight, index) => {
                    const pct = Math.max(18, Math.min(100, Math.round(18 + fraction * 82 * weight)));
                    return (
                      <span
                        key={index}
                        className="ob-mic-bar w-1 rounded-full bg-[var(--color-accent)]"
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

        {/* 数据与模型存放目录面板（单层去套娃） */}
        <div className="flex flex-col justify-between gap-4 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-5">
          <div className="flex items-center gap-2.5">
            <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[var(--radius-sm)] bg-[var(--accent-soft)] text-[var(--color-accent-text)]">
              <Folder className="h-[18px] w-[18px]" aria-hidden />
            </div>
            <div>
              <div className="text-[14.5px] font-semibold text-[var(--color-fg)]">数据存放位置</div>
              <div className="text-xs text-[var(--color-fg-muted)]">模型与记录均存于此</div>
            </div>
          </div>

          <div className="flex min-h-[34px] items-center justify-between gap-2 border-t border-[var(--color-line)] pt-3.5">
            <div className="min-w-0 truncate font-mono text-xs text-[var(--color-fg)]" title={activeDir}>
              {activeDir}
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
                className="shrink-0 cursor-pointer rounded-[var(--radius-xs)] px-2 py-1 text-xs font-medium text-[var(--color-accent-text)] transition-colors hover:bg-[var(--accent-soft)] disabled:cursor-not-allowed disabled:opacity-45"
              >
                更改
              </button>
            )}
          </div>
        </div>
      </div>

      {permissions.needed && (
        <div className="space-y-3 border-t border-[var(--color-line)] pt-4">
          <div className="flex items-center justify-between gap-2">
            <div className="text-[13.5px] font-semibold text-[var(--color-fg)]">macOS 系统权限</div>
            <span className="text-xs text-[var(--color-fg-muted)]">授权后回到窗口将自动刷新</span>
          </div>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            {macPermCards.map((item) => (
              <div
                key={item.id}
                className="flex flex-col justify-between gap-3 rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-4"
              >
                <div>
                  <div className="text-[13px] font-medium text-[var(--color-fg)]">{item.title}</div>
                  <div className="mt-0.5 text-xs leading-snug text-[var(--color-fg-muted)]">{item.desc}</div>
                  {item.error ? (
                    <p role="alert" className="mt-1.5 text-[11px] text-[var(--color-err)]">{item.error}</p>
                  ) : (
                    !item.ready && item.pending && (
                      <p className="mt-1.5 text-[11px] text-[var(--color-warn)]">{item.pending}</p>
                    )
                  )}
                </div>
                <div className="flex items-center justify-between">
                  {item.ready ? (
                    <span className="text-xs font-medium text-[var(--color-ok)]">✓ 已授权</span>
                  ) : (
                    <Button
                      size="sm"
                      variant={item.required ? "primary" : "ghost"}
                      disabled={item.disabled}
                      onClick={item.onAction}
                      className={cn("h-7 px-3 text-xs")}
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
  );
}
