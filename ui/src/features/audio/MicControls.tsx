import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Meter } from "@/components/ui/Meter";
import { useAudioDevices } from "@/features/audio/devices";
import { useMicLevel } from "@/features/audio/useMicLevel";
import { floatingOrbWaveScale } from "@/floating-orb/interaction";
import { CMD, cmd } from "@/lib/tauri";
import { useDictPrefs } from "@/store/useDictPrefs";

const DEFAULT_INPUT_VALUE = "";
const ACTIVE_SPEECH_THRESHOLD = 0.08;
const ACTIVE_HOLD_MS = 800;

/**
 * 麦克风被系统拒绝（macOS 授权、Windows 隐私设置）后只能去系统设置里打开。
 * Windows 上被拒时采集照常启动、只是录到静音，所以切回窗口时要重查。
 */
export function useMicPermissionDenied(startError: string) {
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

/** 麦克风设备选择下拉框：与语音输入、实时字幕、引导页共用全局 `micDeviceId`。 */
export function MicDeviceSelect({
  ariaLabel = "麦克风",
  className,
  onChangeDevice,
}: {
  ariaLabel?: string;
  className?: string;
  onChangeDevice?: (deviceName: string) => void;
}) {
  const micDeviceId = useDictPrefs((s) => s.prefs.micDeviceId);
  const patch = useDictPrefs((s) => s.patch);
  const { inputs } = useAudioDevices();

  return (
    <Select
      className={className}
      aria-label={ariaLabel}
      searchable={inputs.length > 5}
      searchPlaceholder="搜索麦克风…"
      value={micDeviceId || DEFAULT_INPUT_VALUE}
      onChange={(e) => {
        const next = e.target.value;
        void patch({ micDeviceId: next });
        onChangeDevice?.(next);
      }}
    >
      <option value={DEFAULT_INPUT_VALUE}>系统默认</option>
      {inputs.map((device) => (
        <option key={device.name} value={device.name}>{device.name}</option>
      ))}
    </Select>
  );
}

/**
 * 设置页用的平铺实时输入电平指示行：
 * 仅在专门的麦克风/音频设置页挂载，避免驻留主页长期占用麦克风或触发蓝牙耳机切通话模式。
 */
export function MicInputLevelRow() {
  const micDeviceId = useDictPrefs((s) => s.prefs.micDeviceId);
  const { level, startError } = useMicLevel(micDeviceId, { processed: true });
  const mic = useMicPermissionDenied(startError);
  const [active, setActive] = useState(false);
  const holdTimerRef = useRef(0);

  const fraction = mic.denied || startError ? 0 : floatingOrbWaveScale(level);

  useEffect(() => {
    window.clearTimeout(holdTimerRef.current);
    setActive(false);
  }, [micDeviceId]);

  useEffect(() => {
    if (mic.denied || startError) {
      window.clearTimeout(holdTimerRef.current);
      setActive(false);
      return;
    }
    if (fraction > ACTIVE_SPEECH_THRESHOLD) {
      setActive(true);
      window.clearTimeout(holdTimerRef.current);
      holdTimerRef.current = window.setTimeout(() => setActive(false), ACTIVE_HOLD_MS);
    }
  }, [fraction, mic.denied, startError]);

  useEffect(() => () => window.clearTimeout(holdTimerRef.current), []);

  if (mic.denied) {
    return (
      <Row
        label="输入电平"
        message={
          <span role="alert" className="text-[var(--color-err)]">
            麦克风权限已被拒绝{mic.error && `：${mic.error}`}
          </span>
        }
      >
        <Button size="sm" variant="primary" onClick={mic.openSettings}>
          打开系统设置
        </Button>
      </Row>
    );
  }

  return (
    <Row
      label="输入电平"
      hint="对着麦克风说句话，观察电平条是否有变化以确认当前设备能正常收音。"
      message={
        startError ? (
          <span role="alert" className="text-[var(--color-err)]">
            无法使用麦克风：{startError}
          </span>
        ) : undefined
      }
    >
      <div className="flex items-center gap-3">
        <Meter value={fraction} label="输入电平" kind="level" className="h-1.5 w-44" />
        <span
          className={
            active
              ? "w-14 text-right text-xs font-medium text-[var(--color-ok)]"
              : "w-14 text-right text-xs text-[var(--color-fg-subtle)]"
          }
        >
          {active ? "收音正常" : "等待收音"}
        </span>
      </div>
    </Row>
  );
}
