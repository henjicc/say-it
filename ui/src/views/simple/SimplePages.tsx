import { useEffect, useRef, useState } from "react";
import { ChevronRight, CircleAlert, Mic, Sparkles } from "lucide-react";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { Button } from "@/components/ui/Button";
import { Group, Row, ROW_CONTROL_W, SliderRow } from "@/components/ui/Group";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { FLOATING_ORB_OPACITY_RANGE, FLOATING_ORB_SIZE_PERCENT_RANGE } from "@/floating-orb/interaction";
import { useAsrUsageIssue } from "@/features/models/usage";
import { isManagedProvider, providerReady } from "@/features/models/providerModels";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { useTranslationLanguageOptions } from "@/features/translation/languages";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useSubtitleStore } from "@/store/useSubtitleStore";
import { useThemeStore } from "@/store/useThemeStore";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";
import { useUiStore } from "@/store/useUiStore";
import { AsrModelRow, MicRow, ShortcutRows } from "@/views/dictation/DictationSections";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { useStartupSettings } from "@/views/SettingsStartupPanel";
import { SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow, SubtitleOutputRow, SubtitleSourceRow } from "@/views/subtitles/SubtitleSections";
import { SubtitleRunButton, useSubtitlePreviewLifecycle } from "@/views/subtitles/SubtitlesPage";
import { MeetingPanel } from "@/views/transcription/MeetingPanel";
import { TranscriptionView } from "@/views/TranscriptionView";

type SimpleDictFeature = "dictate" | "polish" | "orb";

const DICTATION_SCENES = ["dictationRealtime", "dictationFile"];

const POLISH_LEVEL_OPTIONS: TabItem<PolishLevel>[] = [
  { key: "light", label: "轻" },
  { key: "medium", label: "中" },
  { key: "high", label: "高" },
];

const SIMPLE_DICT_FEATURES: Array<{ key: SimpleDictFeature; label: string; icon: React.ReactNode }> = [
  { key: "dictate", label: "按键听写", icon: <Mic className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "polish", label: "智能润色", icon: <Sparkles className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "orb", label: "悬浮球", icon: <FloatingOrbIcon className="h-3.5 w-3.5" strokeWidth={1.8} /> },
];

function SimpleReadinessBadge() {
  const { data: setupStatus, error, refresh } = useCachedQuery(setupStatusQuery);
  const [detailOpen, setDetailOpen] = useState(false);
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const modelIssue = useAsrUsageIssue(asrModel, DICTATION_SCENES);
  const orbEnabled = useFloatingOrbStore((s) => s.settings.enabled);
  const gestureEnabled = useMouseGestureStore((s) => s.settings.enabled);
  const hasOtherTrigger = orbEnabled || gestureEnabled;
  const failed = Boolean(error) && !setupStatus;
  const pending = setupStatus
    ? setupStatus.checks.filter((check) => check.status !== "ready" && !(check.id === "shortcut" && hasOtherTrigger)).length
    : 0;

  const wasOpen = useRef(false);
  useEffect(() => {
    if (wasOpen.current && !detailOpen) void refresh();
    wasOpen.current = detailOpen;
  }, [detailOpen, refresh]);

  const hasIssue = failed || pending > 0 || Boolean(modelIssue);
  if (!hasIssue) {
    return (
      <span className="inline-flex items-center gap-2 text-[13px] font-medium text-[var(--color-fg)]">
        <span className="h-2 w-2 rounded-full bg-[var(--color-ok)]" aria-hidden />
        已就绪
      </span>
    );
  }

  return (
    <>
      <div className="flex items-center gap-2 text-[13px] text-[var(--color-fg)]">
        <CircleAlert className="h-4 w-4 flex-none text-[var(--color-warn)]" aria-hidden />
        <span role="status" className="truncate">
          {failed ? "环境检查失败" : pending > 0 ? `${pending} 项需要处理` : modelIssue}
        </span>
        {(failed || pending > 0) && (
          <Button size="sm" onClick={() => setDetailOpen(true)}>查看</Button>
        )}
      </div>
      <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title="环境状态" className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

export function SimpleDictation() {
  const [feature, setFeature] = useState<SimpleDictFeature>("dictate");
  const [tryText, setTryText] = useState("");

  const shortcutLabel = useDictationStore((s) => s.shortcutLabel);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);

  const prefs = useDictPrefs((s) => s.prefs);
  const patchDict = useDictPrefs((s) => s.patch);

  const floatingOrb = useFloatingOrbStore((s) => s.settings);
  const floatingOrbBusy = useFloatingOrbStore((s) => s.busy);
  const floatingOrbError = useFloatingOrbStore((s) => s.error);
  const setFloatingOrbEnabled = useFloatingOrbStore((s) => s.setEnabled);
  const setFloatingOrbAutoEnter = useFloatingOrbStore((s) => s.setAutoEnter);
  const updateFloatingOrbAppearance = useFloatingOrbStore((s) => s.updateAppearance);

  const mouseGesture = useMouseGestureStore((s) => s.settings);
  const mouseGestureBusy = useMouseGestureStore((s) => s.busy);
  const mouseGestureError = useMouseGestureStore((s) => s.error);
  const updateMouseGesture = useMouseGestureStore((s) => s.update);

  const demoKind: FeatureDemoKind = feature === "dictate"
    ? "dictate"
    : feature === "polish"
      ? "polish"
      : mouseGesture.enabled
        ? (mouseGesture.mode === "direct" ? "shakeDirect" : "shake")
        : "orb";

  const activePolishLevel: PolishLevel = prefs.smartPolishLevels[POLISH_SCENE_GROUPS[0].scenes[0]] ?? "medium";
  const setAllPolishLevel = (level: PolishLevel) => {
    const allScenes = POLISH_SCENE_GROUPS.flatMap((group) => group.scenes);
    void patchDict({
      smartPolishLevels: {
        ...prefs.smartPolishLevels,
        ...Object.fromEntries(allScenes.map((scene) => [scene, level])),
      },
    });
  };

  const tryPlaceholder = feature === "orb"
    ? (mouseGesture.enabled ? "点这里，晃动鼠标或点悬浮球试说一句…" : "点这里，点悬浮球试说一句…")
    : `点这里，按 ${shortcutLabel || "快捷键"} 试说一句…`;

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto md:flex-row md:overflow-hidden">
      {/* 左主区：纯净单一演示动画 + 就地试说输入框 */}
      <div className="flex min-w-0 flex-[1.24] flex-col justify-between border-b border-[var(--color-line)] px-8 py-6 md:border-r md:border-b-0">
        <div className="flex min-h-7 items-center justify-between gap-3">
          <SimpleReadinessBadge />
        </div>

        <div className="my-auto py-4">
          <FeatureDemo
            key={demoKind}
            kind={demoKind}
            keyLabel={shortcutLabel || undefined}
            hold={pressHoldMode}
          />
        </div>

        <div className="border-t border-[var(--color-line)] pt-4">
          <Input
            aria-label="现场试说"
            value={tryText}
            onChange={(event) => setTryText(event.target.value)}
            placeholder={tryPlaceholder}
            className="h-9"
          />
        </div>
      </div>

      {/* 右主区：功能切换入口 + 对应精简设置流（与左侧动画严格 1:1 联动） */}
      <div className="flex min-w-0 flex-1 flex-col overflow-y-auto px-8 py-6">
        <div
          role="tablist"
          aria-label="语音输入功能"
          className="mb-6 grid h-[34px] w-full grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
        >
          {SIMPLE_DICT_FEATURES.map((item) => {
            const active = feature === item.key;
            return (
              <button
                key={item.key}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => setFeature(item.key)}
                className={cn(
                  "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12.5px] transition-colors duration-[var(--dur-fast)]",
                  "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                  active
                    ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-semibold text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                    : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
                )}
              >
                {item.icon}
                <span className="truncate">{item.label}</span>
              </button>
            );
          })}
        </div>

        {feature === "dictate" && (
          <Group>
            <ShortcutRows />
            <AsrModelRow />
            <MicRow />
          </Group>
        )}

        {feature === "polish" && (
          <Group>
            <Row label="启用智能润色" hint="识别结束后自动去口头禅、纠正改口并补全标点。">
              <Switch
                checked={prefs.smartProcessingEnabled}
                onChange={(value) => void patchDict({ smartProcessingEnabled: value })}
                label="启用智能润色"
              />
            </Row>
            {prefs.smartProcessingEnabled && (
              <>
                <SmartLlmRow label="润色模型" />
                <Row label="整理程度" hint="轻：只去语气词加标点；中：去掉口头禅与改口；高：重组语序分点。">
                  <Tabs<PolishLevel>
                    variant="view"
                    ariaLabel="整理程度"
                    tabs={POLISH_LEVEL_OPTIONS}
                    active={activePolishLevel}
                    onChange={setAllPolishLevel}
                  />
                </Row>
              </>
            )}
          </Group>
        )}

        {feature === "orb" && (
          <Group>
            <Row
              label="晃动鼠标唤出"
              hint="快速左右晃动鼠标，立即在光标旁唤出悬浮球或直接开始说话。"
              message={mouseGestureError && <span role="alert" className="text-[var(--color-err)]">鼠标手势不可用：{mouseGestureError}</span>}
            >
              <Switch
                checked={mouseGesture.enabled}
                disabled={mouseGestureBusy}
                onChange={(enabled) => void updateMouseGesture({ enabled }).catch(() => undefined)}
                label="晃动鼠标唤出"
              />
            </Row>
            {mouseGesture.enabled && (
              <Row label="晃动后">
                <Tabs<"confirm" | "direct">
                  variant="view"
                  ariaLabel="晃动后"
                  tabs={[
                    { key: "confirm", label: "弹出悬浮球" },
                    { key: "direct", label: "直接开始" },
                  ]}
                  active={mouseGesture.mode}
                  onChange={(mode) => void updateMouseGesture({ mode }).catch(() => undefined)}
                />
              </Row>
            )}
            <Row label="说完自动回车" hint="识别完成后自动发送。">
              <Switch
                checked={floatingOrb.autoEnter}
                disabled={floatingOrbBusy}
                onChange={(enabled) => void setFloatingOrbAutoEnter(enabled).catch(() => undefined)}
                label="说完自动回车"
              />
            </Row>
            <Row
              label="常驻桌面悬浮球"
              hint="在桌面显示一个可随时点击开始说话的悬浮球；同时开启晃动唤出时，晃动会把悬浮球召到光标旁。"
              message={floatingOrbError && <span role="alert" className="text-[var(--color-err)]">保存悬浮球设置失败：{floatingOrbError}</span>}
            >
              <Switch
                checked={floatingOrb.enabled}
                disabled={floatingOrbBusy}
                onChange={(enabled) => void setFloatingOrbEnabled(enabled).catch(() => undefined)}
                label="常驻桌面悬浮球"
              />
            </Row>
            {floatingOrb.enabled && (
              <>
                <SliderRow
                  label="大小"
                  min={FLOATING_ORB_SIZE_PERCENT_RANGE.min}
                  max={FLOATING_ORB_SIZE_PERCENT_RANGE.max}
                  step={1}
                  value={floatingOrb.sizePercent}
                  format={(value) => `${(value / 10).toFixed(1)}%`}
                  onChange={(sizePercent) => void updateFloatingOrbAppearance({ sizePercent }).catch(() => undefined)}
                />
                <SliderRow
                  label="不透明度"
                  min={FLOATING_ORB_OPACITY_RANGE.min}
                  max={FLOATING_ORB_OPACITY_RANGE.max}
                  step={1}
                  value={floatingOrb.opacity}
                  format={(value) => `${value}%`}
                  onChange={(opacity) => void updateFloatingOrbAppearance({ opacity }).catch(() => undefined)}
                />
              </>
            )}
          </Group>
        )}
      </div>
    </div>
  );
}

export function SimpleSubtitles() {
  useSubtitlePreviewLifecycle();
  const { prefs, running, patch } = useSubtitleStore();
  const { targetOptions } = useTranslationLanguageOptions(prefs.translationSourceLang, prefs.translationTargetLang);

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto md:flex-row md:overflow-hidden">
      <div className="flex min-w-0 flex-[1.24] flex-col items-center justify-center gap-6 border-b border-[var(--color-line)] px-8 py-8 md:border-r md:border-b-0">
        <div className="w-full max-w-[440px] space-y-1.5 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-surface)] px-5 py-4 text-center">
          <div className="text-[15px] font-medium text-[var(--color-fg)]">
            {running ? "实时字幕运行中…" : "实时字幕将浮在屏幕上方显示"}
          </div>
          {prefs.translationEnabled && (
            <div className="text-[13px] text-[var(--color-fg-muted)]">
              Real-time captions appear above your active window.
            </div>
          )}
        </div>
        <SubtitleRunButton className="h-9 min-w-[160px]" />
      </div>

      <div className="flex min-w-0 flex-1 flex-col justify-center overflow-y-auto px-8 py-6">
        <Group>
          <SubtitleSourceRow />
          <SubtitleAsrRow />
          <Row label="双语翻译">
            <Switch
              checked={prefs.translationEnabled}
              onChange={(translationEnabled) => patch({ translationEnabled })}
              label="双语翻译"
            />
          </Row>
          {prefs.translationEnabled && (
            <>
              <TranslationModelRow />
              <Row label="目标语言">
                <Select
                  className={ROW_CONTROL_W}
                  aria-label="目标语言"
                  value={prefs.translationTargetLang}
                  onChange={(event) => patch({ translationTargetLang: event.target.value })}
                >
                  {targetOptions.map((option) => (
                    <option key={option.value} value={option.value} disabled={option.disabled}>
                      {option.label}
                    </option>
                  ))}
                </Select>
              </Row>
            </>
          )}
          <SubtitleOutputRow />
        </Group>
      </div>
    </div>
  );
}

export function SimpleTranscription() {
  const setTab = useTranscriptionStore((s) => s.setTab);
  useEffect(() => setTab("transcribe"), [setTab]);
  return (
    <div className="min-h-0 flex-1 overflow-y-auto px-8 py-6">
      <div className="mx-auto flex w-full max-w-[920px] flex-col gap-5">
        <MeetingPanel simple />
        <TranscriptionView />
      </div>
    </div>
  );
}

export function SimpleSettings() {
  const { startup, startupMsg, saveStartup } = useStartupSettings();
  const cueEnabled = useDictPrefs((s) => s.prefs.cueEnabled);
  const patchDict = useDictPrefs((s) => s.patch);
  const tone = useThemeStore((s) => s.theme.tone);
  const patchTheme = useThemeStore((s) => s.patch);
  const setView = useUiStore((s) => s.setView);
  const switchLayoutMode = useUiStore((s) => s.switchLayoutMode);
  const configured = useProviderStore((s) => s.profiles)
    .filter((profile) => profile.enabled && profile.status?.hasApiKey)
    .map((profile) => profile.displayName);
  const managed = useProviderStore((s) => s.profiles).filter(isManagedProvider);

  const manageKeys = () => {
    const target = managed.find((profile) => !providerReady(profile)) ?? managed[0];
    switchLayoutMode("pro");
    useUiStore.getState().openModels(target ? `provider:${target.id}` : "usage");
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto px-8 py-6">
      <div className="mx-auto w-full max-w-[560px]">
        <div className="mb-5 flex items-center justify-between border-b border-[var(--color-line)] pb-3.5">
          <h2 className="text-[17px] font-semibold tracking-tight text-[var(--color-fg)]">设置</h2>
          <Button size="sm" variant="text" onClick={() => setView("dictation")}>返回</Button>
        </div>

        <Group>
          <Row label="外观">
            <Tabs
              variant="view"
              ariaLabel="外观"
              tabs={[{ key: "dark", label: "深色" }, { key: "light", label: "浅色" }]}
              active={tone}
              onChange={(value) => patchTheme({ tone: value as "dark" | "light" })}
            />
          </Row>
          <Row label="开机自启" message={startupMsg && <span>{startupMsg}</span>}>
            <Switch
              checked={!!startup.autostart}
              onChange={(value) => void saveStartup({ autostart: value, silentStart: startup.silentStart })}
              label="开机自启"
            />
          </Row>
          <Row label="提示音">
            <Switch
              checked={cueEnabled}
              onChange={(value) => void patchDict({ cueEnabled: value })}
              label="提示音"
            />
          </Row>
          <Row label="服务密钥">
            <button
              type="button"
              onClick={manageKeys}
              className="inline-flex max-w-52 cursor-pointer items-center gap-1 truncate rounded-[var(--radius-sm)] px-2 py-1 text-[13px] text-[var(--color-accent-text)] transition-colors hover:bg-[var(--accent-soft)]"
            >
              <span className="truncate">{configured.length ? configured.join("、") : "去配置"}</span>
              <ChevronRight className="h-3.5 w-3.5 flex-none" aria-hidden />
            </button>
          </Row>
        </Group>
      </div>
    </div>
  );
}
