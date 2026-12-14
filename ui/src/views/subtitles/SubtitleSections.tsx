import { useEffect } from "react";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Tabs } from "@/components/ui/Tabs";
import { ShortcutRecorder } from "@/features/dictation/ShortcutRecorder";
import { clearSubtitleShortcut, setSubtitleShortcut } from "@/features/subtitles/controller";
import {
  useSubtitleStore,
  buildSubtitleSource,
  parseSubtitleSource,
  type SubtitleMode,
  type SubtitleOutputMode,
} from "@/store/useSubtitleStore";
import { useAudioDevices } from "@/features/audio/devices";
import { useDictPrefs } from "@/store/useDictPrefs";
import { SUBTITLE_ASR_MODEL_OPTIONS } from "@/features/asr/modelOptions";
import { isMacOS, isWindows } from "@/lib/platform";
import { useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { useAsrUsageIssue, useOfferedAsrOptions } from "@/features/models/usage";

const systemAudioSupported = isWindows || isMacOS;
const SUBTITLE_SCENES = ["subtitles"];
const systemAudioSupportsDeviceSelection = isWindows;

export function SubtitleShortcutRow() {
  const shortcut = useSubtitleStore((s) => s.shortcut);
  return (
    <Row label="快捷键" hint="用快捷键开始或停止实时字幕；按 Esc 取消录制，聚焦后按 Delete 清除。">
      <div className={ROW_CONTROL_W}>
        <ShortcutRecorder
          value={shortcut}
          ariaLabel="实时字幕快捷键"
          onChange={setSubtitleShortcut}
          onClear={clearSubtitleShortcut}
        />
      </div>
    </Row>
  );
}

/** 声音来源。麦克风设备与语音输入共用全局偏好，这里只决定用麦克风还是系统音频。 */
export function SubtitleSourceRow() {
  const prefs = useSubtitleStore((s) => s.prefs);
  const running = useSubtitleStore((s) => s.running);
  const patch = useSubtitleStore((s) => s.patch);
  const { inputs, outputs } = useAudioDevices();
  const micDeviceId = useDictPrefs((s) => s.prefs.micDeviceId);
  const dictPatch = useDictPrefs((s) => s.patch);
  const parsedSource = parseSubtitleSource(prefs.source);
  useEffect(() => {
    if (!systemAudioSupported && parsedSource.kind === "system") {
      patch({ source: buildSubtitleSource("mic") });
    }
  }, [parsedSource.kind, patch]);
  const value = parsedSource.kind === "mic" ? buildSubtitleSource("mic", micDeviceId || undefined) : prefs.source;
  const onChange = (nextValue: string) => {
    const next = parseSubtitleSource(nextValue);
    if (next.kind === "mic") dictPatch({ micDeviceId: next.deviceName || "" });
    patch({ source: nextValue });
  };

  return (
    <Row label="声音来源" hint="麦克风适合识别自己说话；系统音频适合给会议、视频或直播配实时字幕。">
      <Select
        className={ROW_CONTROL_W}
        aria-label="声音来源"
        searchable={inputs.length + outputs.length > 5}
        searchPlaceholder="搜索设备…"
        value={value}
        disabled={running}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value={buildSubtitleSource("mic")}>麦克风（系统默认）</option>
        <option value={buildSubtitleSource("system")} disabled={!systemAudioSupported}>
          {systemAudioSupported ? (isMacOS ? "系统音频（需录制权限）" : "系统音频（默认）") : "系统音频（当前平台暂不支持）"}
        </option>
        {inputs.length > 0 && <option value="__group_inputs" disabled>— 输入设备 —</option>}
        {inputs.map((device) => (
          <option key={`in:${device.name}`} value={buildSubtitleSource("mic", device.name)}>{device.name}</option>
        ))}
        {systemAudioSupportsDeviceSelection && outputs.length > 0 && <option value="__group_outputs" disabled>— 输出设备 —</option>}
        {systemAudioSupportsDeviceSelection && outputs.map((device) => (
          <option key={`out:${device.name}`} value={buildSubtitleSource("system", device.name)}>{device.name}</option>
        ))}
      </Select>
    </Row>
  );
}

/** label 是「用途」页里按功能名显示的行名，功能页里用默认名。 */
export function SubtitleAsrRow({ label = "识别模型", hint }: { label?: string; hint?: string } = {}) {
  useModelCatalogRevision();
  const prefs = useSubtitleStore((s) => s.prefs);
  const running = useSubtitleStore((s) => s.running);
  const patch = useSubtitleStore((s) => s.patch);
  const options = useOfferedAsrOptions(SUBTITLE_ASR_MODEL_OPTIONS, prefs.asrModel);
  const issue = useAsrUsageIssue(prefs.asrModel, SUBTITLE_SCENES);
  return (
    <Row label={label} hint={hint} controlId="subtitle-asr-model" message={issue}>
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="subtitle-asr-model"
          value={prefs.asrModel}
          disabled={running}
          options={options}
          panelLabel="选择语音识别模型"
          onChange={(value) => patch({ asrModel: value })}
        />
      </div>
    </Row>
  );
}

export function SubtitleModeRow() {
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  return (
    <Row label="更新方式" hint="单句替换：一句话显示完再换下一句；滚动累积：新内容接在后面滚动。">
      <Tabs
        variant="view"
        ariaLabel="字幕更新方式"
        tabs={[{ key: "replace", label: "单句替换" }, { key: "scroll", label: "滚动累积" }]}
        active={prefs.mode}
        onChange={(mode) => patch({ mode: mode as SubtitleMode })}
      />
    </Row>
  );
}

export function SubtitleOutputRow() {
  const prefs = useSubtitleStore((s) => s.prefs);
  const patch = useSubtitleStore((s) => s.patch);
  const tabs: Array<{ key: SubtitleOutputMode; label: string }> = isWindows
    ? [
        { key: "desktop", label: "桌面" },
        { key: "obs", label: "OBS 浏览器源" },
        { key: "spout2", label: "OBS (Spout2)" },
      ]
    : [
        { key: "desktop", label: "桌面" },
        { key: "obs", label: "OBS" },
      ];
  const hint = isWindows
    ? "桌面：在屏幕上显示悬浮字幕；OBS 浏览器源：通过本地网页接入 OBS，断连时回到桌面；OBS (Spout2)：通过共享透明纹理输出到 OBS，桌面始终隐藏。"
    : "输出到 OBS 前需要先连接 OBS 并安装字幕源；OBS 未就绪时会自动回到桌面。";
  return (
    <Row label="显示在" hint={hint}>
      <Tabs<SubtitleOutputMode>
        variant="view"
        ariaLabel="字幕显示位置"
        tabs={tabs}
        active={prefs.outputMode}
        onChange={(mode) => {
          patch({ outputMode: mode });
        }}
      />
    </Row>
  );
}
