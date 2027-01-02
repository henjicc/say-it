import { Fragment, useEffect, useRef, useState } from "react";
import { useT } from "@/i18n";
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
  SHORT_PRESS_MS,
  MAX_DICTATION_EXTRA_SHORTCUTS,
  type ExtraDictationShortcut,
  type ShortcutTriggerMode,
} from "@/features/dictation/hotkeys";
import { ShortPressRows, supportsShortPress } from "@/views/dictation/ShortPressRows";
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
  const t = useT();
  const shortcut = useDictationStore((s) => s.shortcut);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);
  const profiles = useDictationStore((s) => s.profiles);
  const extraShortcuts = useDictationStore((s) => s.extraShortcuts);
  const capsHoldUnsupported = isMacOS && shortcut.keyCode === "CapsLock";
  const mainBinding = { ...shortcut, triggerMode: pressHoldMode ? "pressHold" as const : "toggle" as const };
  const bindings = [mainBinding, ...extraShortcuts, ...profiles];

  const addExtra = () => {
    if (extraShortcuts.length >= MAX_DICTATION_EXTRA_SHORTCUTS) return;
    const next: ExtraDictationShortcut = {
      ...EMPTY_SHORTCUT,
      shortPressPassthrough: false,
      shortPressMs: SHORT_PRESS_MS.defaultValue,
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
        label={t("dictation.sections.shortcut")}
        hint={isWindows
          ? t("dictation.sections.shortcutHintWin")
          : t("dictation.sections.shortcutHintMac")}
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
        label={t("dictation.sections.triggerMode")}
        hint={capsHoldUnsupported
          ? t("dictation.sections.triggerModeHintMacCaps")
          : t("dictation.sections.triggerModeHint")}
      >
        <Tabs
          variant="view"
          ariaLabel={t("dictation.sections.triggerMode")}
          tabs={[
            { key: "toggle", label: t("dictation.sections.triggerToggle") },
            {
              key: "hold",
              label: t("dictation.sections.triggerHold"),
              disabled: capsHoldUnsupported && !pressHoldMode,
              title: capsHoldUnsupported ? t("dictation.sections.macCapsNoHold") : undefined,
            },
          ]}
          active={pressHoldMode ? "hold" : "toggle"}
          onChange={(key) => { void setPressHoldMode(key === "hold").catch(() => {}); }}
        />
      </Row>
      {supportsShortPress(mainBinding, bindings) && <ShortPressRows />}
      <Row
        label={t("dictation.sections.extraShortcuts")}
        hint={t("dictation.sections.extraShortcutsHint", { max: MAX_DICTATION_EXTRA_SHORTCUTS })}
      >
        <Button
          size="sm"
          disabled={extraShortcuts.length >= MAX_DICTATION_EXTRA_SHORTCUTS}
          onClick={addExtra}
        >
          <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
          {t("dictation.sections.addExtraShortcut")}
        </Button>
      </Row>
      {extraShortcuts.length > 0 && (
        <SubRows>
          {extraShortcuts.map((extra, index) => (
            <Fragment key={extra.id}>
              <div
                className="-mx-2 flex min-h-[42px] items-center justify-between gap-2 rounded-[var(--radius-sm)] px-2 py-1 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]"
              >
                <span className="shrink-0 whitespace-nowrap text-[13.5px] text-[var(--color-fg-muted)]">
                  {t("dictation.sections.extraLabel", { index: index + 1 })}
                </span>
                <div data-row-controls className="flex min-w-0 flex-1 items-center justify-end gap-1.5">
                  <Select
                    className="w-auto shrink-0"
                    aria-label={t("dictation.sections.extraTriggerAria", { index: index + 1 })}
                    value={extra.triggerMode}
                    onChange={(e) =>
                      patchExtra(extra.id, { triggerMode: e.target.value as ShortcutTriggerMode })
                    }
                  >
                    <option value="toggle">{t("dictation.sections.triggerToggle")}</option>
                    <option
                      value="pressHold"
                      disabled={isMacOS && extra.keyCode === "CapsLock"}
                    >
                      {t("dictation.sections.triggerHold")}
                    </option>
                  </Select>
                  <div className="min-w-0 flex-initial">
                    <ShortcutRecorder
                      value={extra}
                      ariaLabel={t("dictation.sections.extraRecorderAria", { index: index + 1 })}
                      onChange={(combo) => patchExtra(extra.id, combo)}
                      onClear={() => patchExtra(extra.id, { ...EMPTY_SHORTCUT })}
                    />
                  </div>
                  <IconButton
                    size="sm"
                    variant="dangerText"
                    className="shrink-0"
                    label={t("dictation.sections.deleteExtraAria", { index: index + 1 })}
                    onClick={() => removeExtra(extra.id)}
                  >
                    <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                  </IconButton>
                </div>
              </div>
              {supportsShortPress(extra, bindings) && <ShortPressRows extraId={extra.id} />}
            </Fragment>
          ))}
        </SubRows>
      )}
    </>
  );
}

export function MicRow({ label }: { label?: string }) {
  const t = useT();
  const resolvedLabel = label ?? t("dictation.sections.mic");
  return (
    <Row label={resolvedLabel} hint={t("dictation.sections.micHint")}>
      <MicDeviceSelect ariaLabel={resolvedLabel} className={ROW_CONTROL_W} />
    </Row>
  );
}

/** 语音输入录音期间临时静音系统默认输出，两种模式共用。 */
export function MuteSystemAudioRow() {
  const t = useT();
  const enabled = useDictPrefs((s) => s.prefs.muteSystemAudio);
  const patch = useDictPrefs((s) => s.patch);
  return (
    <Row
      label={t("dictation.sections.muteSystemAudio")}
      hint={t("dictation.sections.muteSystemAudioHint")}
      controlId="dictation-mute-system-audio"
    >
      <Switch
        id="dictation-mute-system-audio"
        checked={enabled}
        onChange={(checked) => void patch({ muteSystemAudio: checked })}
        label={t("dictation.sections.muteSystemAudio")}
      />
    </Row>
  );
}

/** label 是「用途」页里按功能名显示的行名，功能页里用默认名。 */
export function AsrModelRow({ label, hint }: { label?: string; hint?: string } = {}) {
  const t = useT();
  const resolvedLabel = label ?? t("dictation.sections.asrModel");
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const patch = useDictPrefs((s) => s.patch);
  // 语音输入优先列实时模型，避免同时提供实时与文件模型的供应商（如百炼、本地模型包）重复列出；
  // 仅提供整段识别的供应商（如 DeepSeek、MiMo、智谱、Groq、硅基流动及同类插件）与当前已选模型照常保留。
  const realtimeProviders = new Set(REALTIME_ASR_MODEL_OPTIONS.map((option) => option.providerId));
  const options = useOfferedAsrOptions([
    ...REALTIME_ASR_MODEL_OPTIONS,
    ...DICTATION_FILE_ASR_MODEL_OPTIONS.filter(
      (option) => option.value === asrModel || !realtimeProviders.has(option.providerId),
    ),
  ], asrModel);
  const issue = useAsrUsageIssue(asrModel, DICTATION_SCENES);
  return (
    <Row label={resolvedLabel} hint={hint} controlId="dictation-asr-model" message={issue}>
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="dictation-asr-model"
          value={asrModel}
          options={options}
          panelLabel={t("dictation.sections.pickAsrModel")}
          onChange={(value) => patch({ asrModel: value })}
        />
      </div>
    </Row>
  );
}

/** 只有本地模型包识别需要补标点，其他模型不显示这一行。 */
export function LocalPunctuationRow() {
  const t = useT();
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const enabled = useDictPrefs((s) => s.prefs.localPunctuationEnabled);
  const patch = useDictPrefs((s) => s.patch);
  const pack = useProviderStore((s) => s.profiles.find((profile) => profile.capabilities.includes("punctuation")));
  if (!modelInfo(asrModel)?.protocol.startsWith("local-sherpa")) return null;
  if (!pack?.enabled) {
    return (
      <Row label={t("dictation.sections.autoPunct")} hint={t("dictation.sections.autoPunctInstallHint")}>
        <button type="button" onClick={() => useUiStore.getState().openModels("local")} className="rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] hover:bg-[var(--color-surface-hover)]">
          {pack ? t("dictation.sections.enablePunctPack") : t("dictation.sections.installPunctPack")}
        </button>
      </Row>
    );
  }
  return (
    <Row label={t("dictation.sections.autoPunct")} hint={t("dictation.sections.autoPunctHint")} controlId="dictation-local-punctuation">
      <Switch id="dictation-local-punctuation" checked={enabled} onChange={(checked) => patch({ localPunctuationEnabled: checked })} />
    </Row>
  );
}

/** 只有本地模型显示数字规范化（ITN）开关。 */
export function LocalItnRow() {
  const t = useT();
  useModelCatalogRevision();
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const enabled = useDictPrefs((s) => s.prefs.localItnEnabled);
  const patch = useDictPrefs((s) => s.patch);
  if (!modelInfo(asrModel)?.protocol.startsWith("local-")) return null;
  return (
    <Row
      label={t("dictation.sections.itn")}
      hint={t("dictation.sections.itnHint")}
      controlId="dictation-local-itn"
    >
      <Switch
        id="dictation-local-itn"
        checked={enabled}
        onChange={(checked) => patch({ localItnEnabled: checked })}
        label={t("dictation.sections.itn")}
      />
    </Row>
  );
}

export function InjectMethodRow() {
  const t = useT();
  const injectMethod = useDictationStore((s) => s.injectMethod);
  return (
    <Row label={t("dictation.sections.injectMethod")} hint={t("dictation.sections.injectMethodHint")}>
      <Tabs
        variant="view"
        ariaLabel={t("dictation.sections.injectMethod")}
        tabs={[{ key: "paste", label: t("dictation.common.paste") }, { key: "type", label: t("dictation.common.type") }]}
        active={injectMethod}
        onChange={(key) => setInjectMethod(key as "paste" | "type")}
      />
    </Row>
  );
}

/** 听写预览位置：屏幕底部或跟随鼠标附近，两种模式共用。 */
export function IndicatorPositionRow() {
  const t = useT();
  const position = useDictPrefs((s) => s.prefs.indicatorPosition);
  const patch = useDictPrefs((s) => s.patch);
  return (
    <Row
      label={t("dictation.sections.indicatorPosition")}
      hint={t("dictation.sections.indicatorPositionHint")}
    >
      <Tabs<"bottom" | "cursor">
        variant="view"
        ariaLabel={t("dictation.sections.indicatorPosition")}
        tabs={[
          { key: "bottom", label: t("dictation.sections.indicatorPositionBottom") },
          { key: "cursor", label: t("dictation.sections.indicatorPositionCursor") },
        ]}
        active={position}
        onChange={(next) => { void patch({ indicatorPosition: next }).catch(() => {}); }}
      />
    </Row>
  );
}

/** 控制是否显示录音波形/处理胶囊，关闭后仅显示实时文字预览。 */
export function IndicatorWaveformRow() {
  const t = useT();
  const showWaveform = useDictPrefs((s) => s.prefs.indicatorShowWaveform);
  const patch = useDictPrefs((s) => s.patch);
  return (
    <Row
      label={t("dictation.sections.indicatorShowWaveform")}
      hint={t("dictation.sections.indicatorShowWaveformHint")}
      controlId="dictation-indicator-waveform"
    >
      <Switch
        id="dictation-indicator-waveform"
        checked={showWaveform}
        onChange={(checked) => { void patch({ indicatorShowWaveform: checked }).catch(() => {}); }}
        label={t("dictation.sections.indicatorShowWaveform")}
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
  const t = useT();
  const hotwordCount = useCustomizationStore((s) => s.prefs.hotwords.length);
  const openLexicon = () => useUiStore.setState({ view: "lexicon", lexiconSection: "hotwords" });
  return (
    <>
      <ReadinessGroup />
      <Group title={t("dictation.sections.groupTrigger")}>
        <DictateDemo />
        <ShortcutRows />
        <AutoIntentRow />
      </Group>
      <Group title={t("dictation.sections.groupRecognition")}>
        <MicRow />
        <MuteSystemAudioRow />
        <AsrModelRow />
        <LocalPunctuationRow />
        <LocalItnRow />
        <Row label={t("dictation.sections.lexiconRow")}>
          <button type="button" onClick={openLexicon} className="rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] hover:bg-[var(--color-surface-hover)]">
            {hotwordCount ? t("dictation.sections.hotwordCount", { count: hotwordCount }) : t("dictation.sections.addHotwords")}
          </button>
        </Row>
      </Group>
      <Group title={t("dictation.sections.groupOutput")}>
        <InjectMethodRow />
        <IndicatorPositionRow />
        <IndicatorWaveformRow />
      </Group>
    </>
  );
}

/**
 * 听写现在用不了时的提示：环境检查加上听写所选识别模型的可用性，给出查看入口；一切正常时不占位置。
 * 已启用悬浮球或鼠标手势时，没设主快捷键不算待处理。
 */
function ReadinessGroup() {
  const t = useT();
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
          {failed ? t("dictation.sections.envCheckFailed") : pending ? t("dictation.sections.envPending", { count: pending }) : modelIssue}
        </p>
        {(failed || Boolean(pending)) && (
          <Button size="sm" aria-haspopup="dialog" aria-label={t("dictation.sections.viewEnvStatus")} onClick={() => setDetailOpen(true)}>
            {t("dictation.sections.view")}
          </Button>
        )}
      </div>
      <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title={t("dictation.sections.envStatusTitle")} padded={false} className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

/** page：作为单独一页时，顶部放功能示意并列出大小、不透明度和自动回车；首次引导只要带标题的开关。 */
export function OrbSection({ page = false }: { page?: boolean }) {
  const t = useT();
  const floatingOrb = useFloatingOrbStore((state) => state.settings);
  const floatingOrbError = useFloatingOrbStore((state) => state.error);
  const setFloatingOrbEnabled = useFloatingOrbStore((state) => state.setEnabled);
  const setFloatingOrbAutoEnter = useFloatingOrbStore((state) => state.setAutoEnter);
  const updateFloatingOrbAppearance = useFloatingOrbStore((state) => state.updateAppearance);

  return (
    <Group title={page ? undefined : t("dictation.sections.orbGroup")}>
      {page && <FeatureDemo kind="orb" />}
      <Row
        label={t("dictation.sections.enableOrb")}
        hint={t("dictation.sections.enableOrbHint")}
        message={floatingOrbError && <span role="alert" className="text-[var(--color-err)]">{t("dictation.sections.orbSaveFailed", { error: floatingOrbError })}</span>}
      >
        <Switch
          checked={floatingOrb.enabled}
          onChange={(enabled) => void setFloatingOrbEnabled(enabled).catch(() => undefined)}
          label={t("dictation.sections.enableOrb")}
        />
      </Row>
      {page && (
        <Reveal open={floatingOrb.enabled}>
          <SubRows>
            <SliderRow
              label={t("dictation.sections.orbSize")}
              min={FLOATING_ORB_SIZE_PERCENT_RANGE.min}
              max={FLOATING_ORB_SIZE_PERCENT_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.sizePercent}
              value={floatingOrb.sizePercent}
              format={(value) => `${value}%`}
              onChange={(sizePercent) => void updateFloatingOrbAppearance({ sizePercent }).catch(() => undefined)}
            />
            <SliderRow
              label={t("dictation.sections.orbOpacity")}
              min={FLOATING_ORB_OPACITY_RANGE.min}
              max={FLOATING_ORB_OPACITY_RANGE.max}
              step={1}
              defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.opacity}
              value={floatingOrb.opacity}
              format={(value) => `${value}%`}
              onChange={(opacity) => void updateFloatingOrbAppearance({ opacity }).catch(() => undefined)}
            />
            <Row label={t("dictation.sections.orbAutoEnter")} hint={t("dictation.sections.orbAutoEnterHint")}>
              <Switch
                checked={floatingOrb.autoEnter}
                onChange={(enabled) => void setFloatingOrbAutoEnter(enabled).catch(() => undefined)}
                label={t("dictation.sections.orbAutoEnter")}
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
  const t = useT();
  const mouseGesture = useMouseGestureStore((state) => state.settings);
  const updateMouseGesture = useMouseGestureStore((state) => state.update);

  return (
    <>
      <Row
        label={t("dictation.sections.rapidClick")}
        hint={t("dictation.sections.rapidClickHint")}
        message={message}
      >
        {mouseGesture.rapidClickEnabled && (
          <Select
            className="w-28"
            aria-label={t("dictation.sections.rapidClickCountAria")}
            value={String(mouseGesture.rapidClickCount)}
            onChange={(event) => void updateMouseGesture({ rapidClickCount: Number(event.target.value) }).catch(() => undefined)}
          >
            {RAPID_CLICK_COUNTS.map((count) => (
              <option key={count} value={String(count)}>{t("dictation.sections.rapidClickCountOption", { count })}</option>
            ))}
          </Select>
        )}
        <Switch
          checked={mouseGesture.rapidClickEnabled}
          onChange={(rapidClickEnabled) => void updateMouseGesture({ rapidClickEnabled }).catch(() => undefined)}
          label={t("dictation.sections.rapidClick")}
        />
      </Row>
      <Reveal open={mouseGesture.rapidClickEnabled}>
        <SubRows>
          <Row
            label={t("dictation.sections.rapidClickInputOnly")}
            hint={t("dictation.sections.rapidClickInputOnlyHint")}
          >
            <Switch
              checked={mouseGesture.rapidClickInputOnly}
              onChange={(rapidClickInputOnly) => void updateMouseGesture({ rapidClickInputOnly }).catch(() => undefined)}
              label={t("dictation.sections.rapidClickInputOnly")}
            />
          </Row>
        </SubRows>
      </Reveal>
    </>
  );
}

/** page：作为单独一页时，顶部放功能示意，分组不加标题。 */
export function GestureSection({ page = false }: { page?: boolean }) {
  const t = useT();
  const mouseGesture = useMouseGestureStore((state) => state.settings);
  const mouseGestureError = useMouseGestureStore((state) => state.error);
  const errorOnRapidClick = useMouseGestureStore((state) => state.errorTarget === "rapidClick");
  const updateMouseGesture = useMouseGestureStore((state) => state.update);
  const gestureErrorMessage = mouseGestureError && (
    <span role="alert" className="text-[var(--color-err)]">
      {t("dictation.sections.gestureUnavailable", { error: mouseGestureError })}
    </span>
  );

  return (
    <Group title={page ? undefined : t("dictation.sections.gestureGroup")}>
      {page && <FeatureDemo kind={mouseGesture.mode === "direct" ? "shakeDirect" : "shake"} />}
      <Row
        label={t("dictation.sections.shakeMouse")}
        hint={t("dictation.sections.shakeMouseHint")}
        message={!errorOnRapidClick ? gestureErrorMessage : undefined}
      >
        <Switch
          checked={mouseGesture.enabled}
          onChange={(enabled) => void updateMouseGesture({ enabled }).catch(() => undefined)}
          label={t("dictation.sections.shakeMouse")}
        />
      </Row>
      <Reveal open={mouseGesture.enabled}>
        <SubRows>
          <SliderRow
            label={t("dictation.sections.shakeSensitivity")}
            hint={t("dictation.sections.shakeSensitivityHint")}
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
          <Row label={t("dictation.sections.afterTrigger")}>
            <Select
              className={ROW_CONTROL_W}
              aria-label={t("dictation.sections.afterTrigger")}
              value={mouseGesture.mode}
              onChange={(event) => void updateMouseGesture({ mode: event.target.value as "confirm" | "direct" }).catch(() => undefined)}
            >
              <option value="confirm">{t("dictation.sections.afterTriggerConfirm")}</option>
              <option value="direct">{t("dictation.sections.afterTriggerDirect")}</option>
            </Select>
          </Row>
        </SubRows>
      </Reveal>
    </Group>
  );
}
