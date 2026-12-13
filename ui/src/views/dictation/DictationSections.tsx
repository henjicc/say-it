import { useEffect, useRef, useState } from "react";
import { CircleAlert, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, ROW_CONTROL_W, SliderRow, SubRows } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Modal } from "@/components/ui/Modal";
import { Select } from "@/components/ui/Input";
import { Switch } from "@/components/ui/Switch";

import { Tabs } from "@/components/ui/Tabs";
import { FeatureDemo } from "@/components/FeatureDemo";
import { DICTATION_FILE_ASR_MODEL_OPTIONS, REALTIME_ASR_MODEL_OPTIONS } from "@/features/asr/modelOptions";
import { modelInfo, useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { ModelPicker } from "@/features/models/ModelPicker";
import { useAsrUsageIssue, useOfferedAsrOptions } from "@/features/models/usage";
import { MicDeviceSelect } from "@/features/audio/MicControls";
import {
  setInjectMethod,
  setMainShortcut,
  setPressHoldMode,
  updateExtraShortcuts,
} from "@/features/dictation/controller";
import {
  EMPTY_SHORTCUT,
  MAX_DICTATION_EXTRA_SHORTCUTS,
  type ExtraDictationShortcut,
  type ShortcutTriggerMode,
} from "@/features/dictation/hotkeys";
import { ShortcutRecorder } from "@/features/dictation/ShortcutRecorder";
import { isMacOS, isWindows } from "@/lib/platform";
import { useCustomizationStore } from "@/store/useCustomizationStore";
import { useDictationStore } from "@/store/useDictationStore";
import { useDictPrefs } from "@/store/useDictPrefs";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore } from "@/store/useUiStore";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_OPACITY_RANGE,
  FLOATING_ORB_SIZE_PERCENT_RANGE,
} from "@/floating-orb/interaction";
import { CMD, cmd, type SetupStatus } from "@/lib/tauri";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { AutoIntentRow } from "@/views/smart-text/ModelRows";
import { useCachedQuery } from "@/hooks/useCachedQuery";

const DICTATION_SCENES = ["dictationRealtime", "dictationFile"];

/** 主快捷键 + 触发方式 + 备用快捷键（含鼠标侧键 X1 / X2），两种模式共用。 */
export function ShortcutRows() {
  const shortcut = useDictationStore((s) => s.shortcut);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);
  const extraShortcuts = useDictationStore((s) => s.extraShortcuts);
  const capsHoldUnsupported = isMacOS && shortcut.keyCode === "CapsLock";

  const addExtra = () => {
    if (extraShortcuts.length >= MAX_DICTATION_EXTRA_SHORTCUTS) return;
    const next: ExtraDictationShortcut = {
      ...EMPTY_SHORTCUT,
      id: typeof crypto !== "undefined" && crypto.randomUUID ? crypto.randomUUID() : `extra-${Date.now()}`,
      triggerMode: pressHoldMode ? "pressHold" : "toggle",
    };
    void updateExtraShortcuts([...extraShortcuts, next]).catch(() => {});
  };

  const patchExtra = (id: string, patch: Partial<ExtraDictationShortcut>) => {
    void updateExtraShortcuts(
      extraShortcuts.map((item) => (item.id === id ? { ...item, ...patch } : item)),
    ).catch(() => {});
  };

  const removeExtra = (id: string) => {
    void updateExtraShortcuts(extraShortcuts.filter((item) => item.id !== id)).catch(() => {});
  };

  return (
    <>
      <Row
        label="快捷键"
        hint={isWindows
          ? "点击后按下按键或鼠标侧键（X1 / X2）；支持组合键、右 Alt/Ctrl/Shift 或 Caps Lock + 任意键。按 Esc 取消，聚焦后按 Delete 清除。"
          : "点击后按下想用的按键或鼠标侧键（X1 / X2）；按 Esc 取消录制，聚焦后按 Delete 清除。"}
      >
        <div className={ROW_CONTROL_W}>
          <ShortcutRecorder
            value={shortcut}
            onChange={setMainShortcut}
            onClear={() => setMainShortcut({ ...EMPTY_SHORTCUT })}
          />
        </div>
      </Row>
      <Row
        label="触发方式"
        hint={capsHoldUnsupported
          ? "macOS 的 Caps Lock 仅支持按一下开关模式；如需按住说话请改用 Fn、鼠标侧键或其他快捷键。"
          : "按一下：按一次开始，再按一次结束；按住：按住说话，松开结束。"}
      >
        <Tabs
          variant="view"
          ariaLabel="触发方式"
          tabs={[
            { key: "toggle", label: "按一下" },
            {
              key: "hold",
              label: "按住",
              disabled: capsHoldUnsupported && !pressHoldMode,
              title: capsHoldUnsupported ? "macOS 的 Caps Lock 仅支持按一下开关模式" : undefined,
            },
          ]}
          active={pressHoldMode ? "hold" : "toggle"}
          onChange={(key) => { void setPressHoldMode(key === "hold").catch(() => {}); }}
        />
      </Row>
      <Row
        label="备用快捷键"
        hint={`可额外绑定最多 ${MAX_DICTATION_EXTRA_SHORTCUTS} 个键盘或鼠标侧键（X1 / X2）触发语音输入，并各自独立选择按一下或按住。`}
      >
        <Button
          size="sm"
          disabled={extraShortcuts.length >= MAX_DICTATION_EXTRA_SHORTCUTS}
          onClick={addExtra}
        >
          <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
          添加备用快捷键
        </Button>
      </Row>
      {extraShortcuts.length > 0 && (
        <SubRows>
          {extraShortcuts.map((extra, index) => (
            <div
              key={extra.id}
              className="-mx-2 flex min-h-[42px] items-center justify-between gap-2 rounded-[var(--radius-sm)] px-2 py-1 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]"
            >
              <span className="shrink-0 whitespace-nowrap text-[13.5px] text-[var(--color-fg-muted)]">
                备用 {index + 1}
              </span>
              <div data-row-controls className="flex min-w-0 flex-1 items-center justify-end gap-1.5">
                <Select
                  className="w-auto shrink-0"
                  aria-label={`备用快捷键 ${index + 1} 触发方式`}
                  value={extra.triggerMode}
                  onChange={(e) =>
                    patchExtra(extra.id, { triggerMode: e.target.value as ShortcutTriggerMode })
                  }
                >
                  <option value="toggle">按一下</option>
                  <option
                    value="pressHold"
                    disabled={isMacOS && extra.keyCode === "CapsLock"}
                  >
                    按住
                  </option>
                </Select>
                <div className="min-w-0 max-w-[11rem] flex-initial">
                  <ShortcutRecorder
                    value={extra}
                    ariaLabel={`备用快捷键 ${index + 1}`}
                    onChange={(combo) => patchExtra(extra.id, combo)}
                    onClear={() => patchExtra(extra.id, { ...EMPTY_SHORTCUT })}
                  />
                </div>
                <IconButton
                  size="sm"
                  variant="dangerText"
                  className="shrink-0"
                  label={`删除备用快捷键 ${index + 1}`}
                  onClick={() => removeExtra(extra.id)}
                >
                  <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
              </div>
            </div>
          ))}
        </SubRows>
      )}
    </>
  );
}

export function MicRow({ label = "麦克风" }: { label?: string }) {
  return (
    <Row label={label} hint="语音输入和实时字幕的麦克风共用这一设置。">
      <MicDeviceSelect ariaLabel={label} className={ROW_CONTROL_W} />
    </Row>
  );
}

/** label 是「用途」页里按功能名显示的行名，功能页里用默认名。 */
export function AsrModelRow({ label = "识别模型", hint }: { label?: string; hint?: string } = {}) {
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const patch = useDictPrefs((s) => s.patch);
  // 整段识别的模型也能用于语音输入，但下拉框只列实时模型，免得列表过长；已选的整段识别模型照常保留。
  const options = useOfferedAsrOptions([
    ...REALTIME_ASR_MODEL_OPTIONS,
    ...DICTATION_FILE_ASR_MODEL_OPTIONS.filter((option) => option.value === asrModel),
  ], asrModel);
  const issue = useAsrUsageIssue(asrModel, DICTATION_SCENES);
  return (
    <Row label={label} hint={hint} controlId="dictation-asr-model" message={issue}>
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="dictation-asr-model"
          value={asrModel}
          options={options}
          panelLabel="选择语音识别模型"
          onChange={(value) => patch({ asrModel: value })}
        />
      </div>
    </Row>
  );
}

/** 只有本地模型包识别需要补标点，其他模型不显示这一行。 */
export function LocalPunctuationRow() {
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const enabled = useDictPrefs((s) => s.prefs.localPunctuationEnabled);
  const patch = useDictPrefs((s) => s.patch);
  const pack = useProviderStore((s) => s.profiles.find((profile) => profile.capabilities.includes("punctuation")));
  if (!modelInfo(asrModel)?.protocol.startsWith("local-sherpa")) return null;
  if (!pack?.enabled) {
    return (
      <Row label="自动加标点" hint="本地模型识别出的文字没有标点。安装并启用标点模型包后会自动补上。">
        <button type="button" onClick={() => useUiStore.getState().openModels("local")} className="rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] hover:bg-[var(--color-surface-hover)]">
          {pack ? "启用标点模型包" : "安装标点模型包"}
        </button>
      </Row>
    );
  }
  return (
    <Row label="自动加标点" hint="本地模型识别出的文字没有标点，开启后自动补上标点；这次语音输入会做智能处理时交给大模型整理，不再单独补。" controlId="dictation-local-punctuation">
      <Switch id="dictation-local-punctuation" checked={enabled} onChange={(checked) => patch({ localPunctuationEnabled: checked })} />
    </Row>
  );
}

/** 只有本地模型显示数字规范化（ITN）开关。 */
export function LocalItnRow() {
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const enabled = useDictPrefs((s) => s.prefs.localItnEnabled);
  const patch = useDictPrefs((s) => s.patch);
  if (!modelInfo(asrModel)?.protocol.startsWith("local-")) return null;
  return (
    <Row
      label="数字规范化（ITN）"
      hint="自动将中文口语数字转为阿拉伯数字（如“零点三到零点五”→“0.3到0.5”）。"
      controlId="dictation-local-itn"
    >
      <Switch
        id="dictation-local-itn"
        checked={enabled}
        onChange={(checked) => patch({ localItnEnabled: checked })}
        label="数字规范化（ITN）"
      />
    </Row>
  );
}

export function InjectMethodRow() {
  const injectMethod = useDictationStore((s) => s.injectMethod);
  return (
    <Row label="输入方式" hint="剪贴板粘贴适合长中文；个别软件不支持粘贴时改用逐字输入。">
      <Tabs
        variant="view"
        ariaLabel="输入方式"
        tabs={[{ key: "paste", label: "粘贴" }, { key: "type", label: "逐字输入" }]}
        active={injectMethod}
        onChange={(key) => setInjectMethod(key as "paste" | "type")}
      />
    </Row>
  );
}

/** 基础设置按听写的先后顺序分组：触发 → 识别 → 输出。 */
/** 主快捷键的听写示意，按一下与按住两种触发方式演示不同。 */
function DictateDemo() {
  const shortcutLabel = useDictationStore((s) => s.shortcutLabel);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);
  return <FeatureDemo kind="dictate" keyLabel={shortcutLabel || undefined} hold={pressHoldMode} />;
}

export function BasicsSection() {
  const hotwordCount = useCustomizationStore((s) => s.prefs.hotwords.length);
  const openLexicon = () => useUiStore.setState({ view: "lexicon", lexiconSection: "hotwords" });
  return (
    <>
      <ReadinessGroup />
      <Group title="触发">
        <DictateDemo />
        <ShortcutRows />
        <AutoIntentRow />
      </Group>
      <Group title="识别">
        <MicRow />
        <AsrModelRow />
        <LocalPunctuationRow />
        <LocalItnRow />
        <Row label="热词与上下文">
          <button type="button" onClick={openLexicon} className="rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] hover:bg-[var(--color-surface-hover)]">
            {hotwordCount ? `${hotwordCount} 个热词` : "去词库添加"}
          </button>
        </Row>
      </Group>
      <Group title="输出">
        <InjectMethodRow />
      </Group>
    </>
  );
}

/**
 * 听写现在用不了时的提示：环境检查加上听写所选识别模型的可用性，给出查看入口；一切正常时不占位置。
 * 已启用悬浮球或鼠标手势时，没设主快捷键不算待处理。
 */
function ReadinessGroup() {
  const { data: setupStatus, error, refresh } = useCachedQuery(setupStatusQuery);
  const [detailOpen, setDetailOpen] = useState(false);
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const modelIssue = useAsrUsageIssue(asrModel, DICTATION_SCENES);
  const orbEnabled = useFloatingOrbStore((state) => state.settings.enabled);
  const gestureEnabled = useMouseGestureStore((state) => state.settings.enabled || state.settings.rapidClickEnabled);
  const hasOtherTrigger = orbEnabled || gestureEnabled;
  const failed = Boolean(error) && !setupStatus;
  const pending = setupStatus
    ? setupStatus.checks.filter((check) => check.status !== "ready" && !(check.id === "shortcut" && hasOtherTrigger)).length
    : null;

  // 权限在系统设置里改；关掉详情后再检查一次（进入本页时 useCachedQuery 已经检查过）。
  const wasOpen = useRef(false);
  useEffect(() => {
    if (wasOpen.current && !detailOpen) void refresh();
    wasOpen.current = detailOpen;
  }, [detailOpen, refresh]);

  const ready = pending === 0 && !failed && !modelIssue;
  if ((pending === null && !failed) || ready) return null;
  return (
    <>
      <div className="flex min-h-[var(--row-h)] items-center gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-3.5">
        <CircleAlert aria-hidden className="h-4 w-4 flex-none text-[var(--color-warn)]" />
        <p role="status" className="min-w-0 flex-1 text-[13px] text-[var(--color-fg)]">
          {failed ? "环境检查失败" : pending ? `${pending} 项需要处理` : modelIssue}
        </p>
        {(failed || Boolean(pending)) && <Button size="sm" aria-haspopup="dialog" aria-label="查看环境状态" onClick={() => setDetailOpen(true)}>查看</Button>}
      </div>
      <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title="环境状态" padded={false} className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

/** page：作为单独一页时，顶部放功能示意并列出大小、不透明度和自动回车；首次引导只要带标题的开关。 */
export function OrbSection({ page = false }: { page?: boolean }) {
  const floatingOrb = useFloatingOrbStore((state) => state.settings);
  const floatingOrbError = useFloatingOrbStore((state) => state.error);
  const setFloatingOrbEnabled = useFloatingOrbStore((state) => state.setEnabled);
  const setFloatingOrbAutoEnter = useFloatingOrbStore((state) => state.setAutoEnter);
  const updateFloatingOrbAppearance = useFloatingOrbStore((state) => state.updateAppearance);

  return (
    <Group title={page ? undefined : "悬浮球"}>
      {page && <FeatureDemo kind="orb" />}
      <Row
        label="启用悬浮球"
        hint="点击悬浮球开始或停止语音输入，右键也能调整这些设置。识别结果会保留在剪贴板。"
        message={floatingOrbError && <span role="alert" className="text-[var(--color-err)]">保存悬浮球设置失败：{floatingOrbError}</span>}
      >
        <Switch
          checked={floatingOrb.enabled}
          onChange={(enabled) => void setFloatingOrbEnabled(enabled).catch(() => undefined)}
          label="启用悬浮球"
        />
      </Row>
      {page && (
        <Reveal open={floatingOrb.enabled}>
          <SubRows>
            <SliderRow
              label="大小"
              min={FLOATING_ORB_SIZE_PERCENT_RANGE.min}
              max={FLOATING_ORB_SIZE_PERCENT_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.sizePercent}
              inputScale={0.1}
              value={floatingOrb.sizePercent}
              format={(value) => `${(value / 10).toFixed(1)}%`}
              onChange={(sizePercent) => void updateFloatingOrbAppearance({ sizePercent }).catch(() => undefined)}
            />
            <SliderRow
              label="不透明度"
              min={FLOATING_ORB_OPACITY_RANGE.min}
              max={FLOATING_ORB_OPACITY_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.opacity}
              value={floatingOrb.opacity}
              format={(value) => `${value}%`}
              onChange={(opacity) => void updateFloatingOrbAppearance({ opacity }).catch(() => undefined)}
            />
            <Row label="自动回车" hint="识别完成后自动发送，悬浮球上不再显示回车图标。">
              <Switch
                checked={floatingOrb.autoEnter}
                onChange={(enabled) => void setFloatingOrbAutoEnter(enabled).catch(() => undefined)}
                label="自动回车"
              />
            </Row>
          </SubRows>
        </Reveal>
      )}
    </Group>
  );
}

const RAPID_CLICK_COUNTS = [3, 4, 5, 6, 7, 8, 9, 10] as const;

export function RapidClickRow({ message }: { message?: React.ReactNode } = {}) {
  const mouseGesture = useMouseGestureStore((state) => state.settings);
  const updateMouseGesture = useMouseGestureStore((state) => state.update);

  return (
    <>
      <Row
        label="左键快速连击"
        hint="连续快速点击鼠标左键，立即在光标旁唤出悬浮球或直接开始说话。"
        message={message}
      >
        {mouseGesture.rapidClickEnabled && (
          <Select
            className="w-28"
            aria-label="连击次数"
            value={String(mouseGesture.rapidClickCount)}
            onChange={(event) => void updateMouseGesture({ rapidClickCount: Number(event.target.value) }).catch(() => undefined)}
          >
            {RAPID_CLICK_COUNTS.map((count) => <option key={count} value={String(count)}>{`连击 ${count} 次`}</option>)}
          </Select>
        )}
        <Switch
          checked={mouseGesture.rapidClickEnabled}
          onChange={(rapidClickEnabled) => void updateMouseGesture({ rapidClickEnabled }).catch(() => undefined)}
          label="左键快速连击"
        />
      </Row>
      <Reveal open={mouseGesture.rapidClickEnabled}>
        <SubRows>
          <Row
            label="仅在输入框内触发"
            hint="只在文字输入区域连击生效，避免点按钮、空白处或玩游戏时误触发；自绘输入框与终端会结合文字光标自动识别。"
          >
            <Switch
              checked={mouseGesture.rapidClickInputOnly}
              onChange={(rapidClickInputOnly) => void updateMouseGesture({ rapidClickInputOnly }).catch(() => undefined)}
              label="仅在输入框内触发"
            />
          </Row>
        </SubRows>
      </Reveal>
    </>
  );
}

/** page：作为单独一页时，顶部放功能示意，分组不加标题。 */
export function GestureSection({ page = false }: { page?: boolean }) {
  const mouseGesture = useMouseGestureStore((state) => state.settings);
  const mouseGestureError = useMouseGestureStore((state) => state.error);
  const errorOnRapidClick = useMouseGestureStore((state) => state.errorTarget === "rapidClick");
  const updateMouseGesture = useMouseGestureStore((state) => state.update);
  const gestureErrorMessage = mouseGestureError && (
    <span role="alert" className="text-[var(--color-err)]">鼠标手势不可用：{mouseGestureError}</span>
  );

  return (
    <Group title={page ? undefined : "鼠标手势"}>
      {page && <FeatureDemo kind={mouseGesture.mode === "direct" ? "shakeDirect" : "shake"} />}
      <Row
        label="晃动鼠标唤出"
        hint="快速左右晃动鼠标，立即在光标旁唤出悬浮球或直接开始说话。"
        message={!errorOnRapidClick ? gestureErrorMessage : undefined}
      >
        <Switch
          checked={mouseGesture.enabled}
          onChange={(enabled) => void updateMouseGesture({ enabled }).catch(() => undefined)}
          label="晃动鼠标唤出"
        />
      </Row>
      <Reveal open={mouseGesture.enabled}>
        <SubRows>
          <SliderRow
            label="晃动灵敏度"
            hint="数值越低越不容易误触发。"
            min={0}
            max={100}
            step={5}
            defaultValue={50}
            value={mouseGesture.sensitivity}
            format={(value) => `${value}%`}
            onChange={(sensitivity) => void updateMouseGesture({ sensitivity }).catch(() => undefined)}
          />
        </SubRows>
      </Reveal>
      <RapidClickRow message={errorOnRapidClick ? gestureErrorMessage : undefined} />
      <Reveal open={mouseGesture.enabled || mouseGesture.rapidClickEnabled}>
        <SubRows>
          <Row label="唤出后">
            <Select
              className={ROW_CONTROL_W}
              aria-label="唤出后"
              value={mouseGesture.mode}
              onChange={(event) => void updateMouseGesture({ mode: event.target.value as "confirm" | "direct" }).catch(() => undefined)}
            >
              <option value="confirm">显示悬浮球，点击后开始</option>
              <option value="direct">直接开始或停止</option>
            </Select>
          </Row>
        </SubRows>
      </Reveal>
    </Group>
  );
}
