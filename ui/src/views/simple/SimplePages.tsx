import { useEffect, useRef, useState } from "react";
import { ChevronRight, CircleAlert, Languages, MessageCircleQuestion, Mic, PencilLine, Sparkles } from "lucide-react";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { Button } from "@/components/ui/Button";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Reveal, Row, SliderRow, SubRows } from "@/components/ui/Group";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_OPACITY_RANGE,
  FLOATING_ORB_SIZE_PERCENT_RANGE,
} from "@/floating-orb/interaction";
import { useAsrUsageIssue } from "@/features/models/usage";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { shortcutLabel } from "@/features/dictation/hotkeys";
import { shortcutBindingsQuery } from "@/features/hotkeys/catalog";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useUiStore, type AssistantActionKey } from "@/store/useUiStore";
import { AsrModelRow, MicRow, RapidClickRow, ShortcutRows } from "@/views/dictation/DictationSections";
import { PersonaModal } from "@/views/CustomizationView";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { QuickSnippetsModal } from "@/views/QuickSnippetsPanel";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { AutoIntentRow, SmartLlmRow } from "@/views/smart-text/ModelRows";
import { useActiveAppContextToggle } from "@/features/models/OnlineScreenNoticeModal";
import { SimpleAssistantControls } from "@/views/VoiceAssistantPanel";
import { SimpleSplit } from "./SimpleSplit";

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

const SIMPLE_MORE_FEATURES: Array<{ key: AssistantActionKey; label: string; icon: React.ReactNode; demo: FeatureDemoKind }> = [
  { key: "translateSpeech", label: "翻译输入", icon: <Languages className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />, demo: "translate" },
  { key: "editSelection", label: "选区编辑", icon: <PencilLine className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />, demo: "edit" },
  { key: "ask", label: "智能助手", icon: <MessageCircleQuestion className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />, demo: "ask" },
];

function SimpleReadinessFoot() {
  const { data: setupStatus, error, refresh } = useCachedQuery(setupStatusQuery);
  const [detailOpen, setDetailOpen] = useState(false);
  const asrModel = useDictPrefs((s) => s.prefs.asrModel);
  const modelIssue = useAsrUsageIssue(asrModel, DICTATION_SCENES);
  const orbEnabled = useFloatingOrbStore((s) => s.settings.enabled);
  const gestureEnabled = useMouseGestureStore((s) => s.settings.enabled || s.settings.rapidClickEnabled);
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
      <div className="flex h-6 items-center gap-2 text-xs text-[var(--color-fg-subtle)]">
        <span className="h-[7px] w-[7px] rounded-full bg-[var(--color-ok)]" aria-hidden />
        已就绪
      </div>
    );
  }

  return (
    <>
      <div className="flex min-h-6 items-center justify-between gap-2 text-xs text-[var(--color-fg)]">
        <span className="flex min-w-0 items-center gap-1.5">
          <CircleAlert className="h-3.5 w-3.5 flex-none text-[var(--color-warn)]" aria-hidden />
          <span role="status" className="truncate">
            {failed ? "环境检查失败" : pending > 0 ? `${pending} 项需要处理` : modelIssue}
          </span>
        </span>
        {(failed || pending > 0) && (
          <Button size="sm" onClick={() => setDetailOpen(true)}>查看</Button>
        )}
      </div>
      <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title="环境状态" padded={false} className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

/** 1. 语音输入：左 368px 顶对齐配置 + 底就绪状态 | 右纯净单一演示动画（可点击气泡原地试说）。 */
export function SimpleDictation() {
  const [feature, setFeature] = useState<SimpleDictFeature>("dictate");
  const [featureDir, setFeatureDir] = useState<SlideDirection>(0);
  const [rulesModalOpen, setRulesModalOpen] = useState(false);
  const [snippetsModalOpen, setSnippetsModalOpen] = useState(false);
  const [personaModalOpen, setPersonaModalOpen] = useState(false);

  const selectFeature = (next: SimpleDictFeature) => {
    if (next === feature) return;
    const prevIdx = SIMPLE_DICT_FEATURES.findIndex((item) => item.key === feature);
    const nextIdx = SIMPLE_DICT_FEATURES.findIndex((item) => item.key === next);
    setFeatureDir(nextIdx > prevIdx ? 1 : -1);
    setFeature(next);
  };

  const shortcutLabel = useDictationStore((s) => s.shortcutLabel);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);
  const dictationPhase = useDictationStore((s) => s.phase);
  const dictationLiveText = useDictationStore((s) => s.liveText);

  const prefs = useDictPrefs((s) => s.prefs);
  const patchDict = useDictPrefs((s) => s.patch);
  const contextToggle = useActiveAppContextToggle("看屏识词");

  const floatingOrb = useFloatingOrbStore((s) => s.settings);
  const floatingOrbError = useFloatingOrbStore((s) => s.error);
  const setFloatingOrbEnabled = useFloatingOrbStore((s) => s.setEnabled);
  const setFloatingOrbAutoEnter = useFloatingOrbStore((s) => s.setAutoEnter);
  const updateFloatingOrbAppearance = useFloatingOrbStore((s) => s.updateAppearance);

  const mouseGesture = useMouseGestureStore((s) => s.settings);
  const mouseGestureError = useMouseGestureStore((s) => s.error);
  const errorOnRapidClick = useMouseGestureStore((s) => s.errorTarget === "rapidClick");
  const updateMouseGesture = useMouseGestureStore((s) => s.update);
  const gestureErrorMessage = mouseGestureError && (
    <span role="alert" className="text-[var(--color-err)]">鼠标手势不可用：{mouseGestureError}</span>
  );

  const demoKind: FeatureDemoKind = feature === "dictate"
    ? "dictate"
    : feature === "polish"
      ? "polish"
      : mouseGesture.enabled
        ? (mouseGesture.mode === "direct" ? "shakeDirect" : "shake")
        : "orb";
  const [prevDemoKind, setPrevDemoKind] = useState<FeatureDemoKind>(demoKind);
  const [demoDir, setDemoDir] = useState<SlideDirection>(0);
  if (demoKind !== prevDemoKind) {
    const groupOf = (kind: FeatureDemoKind) => (kind === "dictate" ? 0 : kind === "polish" ? 1 : 2);
    const prevGroup = groupOf(prevDemoKind);
    const nextGroup = groupOf(demoKind);
    setPrevDemoKind(demoKind);
    setDemoDir(nextGroup === prevGroup ? 0 : nextGroup > prevGroup ? 1 : -1);
  }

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

  return (
    <>
      <SimpleSplit
      controls={
        <>
          <div
            role="tablist"
            aria-label="语音输入功能"
            className="grid h-[32px] w-full grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
          >
            {SIMPLE_DICT_FEATURES.map((item) => {
              const active = feature === item.key;
              return (
                <button
                  key={item.key}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => selectFeature(item.key)}
                  className={cn(
                    "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12px] transition-colors duration-[var(--dur-base)]",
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

          <CrossSlide
            activeKey={feature}
            direction={featureDir}
            layout="flow"
            surfaceClassName="bg-[var(--color-bg)]"
          >
            {feature === "dictate" && (
              <Group>
                <ShortcutRows />
                <AutoIntentRow simple onOpenPolish={() => selectFeature("polish")} />
                <AsrModelRow />
                <MicRow />
              </Group>
            )}

            {feature === "polish" && (
              <div className="flex flex-col gap-6">
                <Group>
                  <Row label="启用智能润色" hint="识别结束后自动去口头禅、纠正改口并补全标点。">
                    <Switch
                      checked={prefs.smartProcessingEnabled}
                      onChange={(value) => void patchDict({ smartProcessingEnabled: value })}
                      label="启用智能润色"
                    />
                  </Row>
                  <Reveal open={prefs.smartProcessingEnabled}>
                    <SubRows>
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
                      <Row
                        label="看屏识词"
                        hint="结合当前窗口文字识别专有名词与指代，大幅提高准确率。使用本地模型时全程不出本机。"
                      >
                        <Switch
                          checked={prefs.activeAppContextEnabled}
                          onChange={contextToggle.toggle}
                          label="看屏识词"
                        />
                      </Row>
                      <Reveal open={prefs.activeAppContextEnabled}>
                        <SubRows>
                          <Row
                            label="屏幕隐私脱敏"
                            hint="在屏幕文字交给模型前，自动遮蔽常见 API 密钥、手机号、证件号与银行卡号；不介意可关闭。"
                          >
                            <Switch
                              checked={prefs.activeAppContextRedactionEnabled}
                              onChange={(value) => void patchDict({ activeAppContextRedactionEnabled: value })}
                              label="屏幕隐私脱敏"
                            />
                          </Row>
                        </SubRows>
                      </Reveal>
                    </SubRows>
                  </Reveal>
                </Group>

                <Group title="个性化与规则">
                  <Row
                    label="个性设定"
                    hint="设置常用人名、专业术语与个人背景，让语音识别和润色更懂你。"
                  >
                    <Button
                      size="sm"
                      variant="text"
                      onClick={() => setPersonaModalOpen(true)}
                      className="pr-1.5 text-[var(--color-fg-muted)]"
                    >
                      <span>常用词与背景</span>
                      <ChevronRight className="h-3.5 w-3.5 opacity-60" strokeWidth={1.75} aria-hidden />
                    </Button>
                  </Row>
                  <Row
                    label="本地规则"
                    hint="按自定义词表或正则清理语气词、规范标点并纠错，在润色之后作最终兜底。"
                  >
                    <Button
                      size="sm"
                      variant="text"
                      onClick={() => setRulesModalOpen(true)}
                      className="pr-1.5"
                    >
                      <span className={prefs.localRulesEnabled ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-muted)]"}>
                        {prefs.localRulesEnabled ? "已开启" : "已关闭"}
                      </span>
                      <ChevronRight className="h-3.5 w-3.5 text-[var(--color-fg-muted)] opacity-60" strokeWidth={1.75} aria-hidden />
                    </Button>
                  </Row>
                  <Row
                    label="快捷短语"
                    hint={isMacOS
                      ? "说完预设触发词直接原样展开整段多行内容，跳过润色零延迟。"
                      : "说完预设触发词直接原样展开整段多行内容，跳过润色零延迟；也可配置纯字母短码在输入法中秒出。"}
                  >
                    <Button
                      size="sm"
                      variant="text"
                      onClick={() => setSnippetsModalOpen(true)}
                      className="pr-1.5"
                    >
                      {(() => {
                        const activeCount = prefs.snippets.filter((item) => item.enabled).length;
                        return (
                          <span className={prefs.snippetsEnabled && activeCount > 0 ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-muted)]"}>
                            {!prefs.snippetsEnabled
                              ? "已关闭"
                              : activeCount > 0
                                ? `${activeCount} 条`
                                : "去添加"}
                          </span>
                        );
                      })()}
                      <ChevronRight className="h-3.5 w-3.5 text-[var(--color-fg-muted)] opacity-60" strokeWidth={1.75} aria-hidden />
                    </Button>
                  </Row>
                </Group>
              </div>
            )}

            {feature === "orb" && (
              <Group>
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
                    <Row label="唤出后" hint="弹出悬浮球：先在光标旁浮现悬浮球，点击后开始；直接开始：触发后立刻开始听写。">
                      <Tabs<"confirm" | "direct">
                        variant="view"
                        ariaLabel="唤出后"
                        tabs={[
                          { key: "confirm", label: "弹出悬浮球" },
                          { key: "direct", label: "直接开始" },
                        ]}
                        active={mouseGesture.mode}
                        onChange={(mode) => void updateMouseGesture({ mode }).catch(() => undefined)}
                      />
                    </Row>
                  </SubRows>
                </Reveal>
                <Row label="说完自动回车" hint="识别完成后自动发送。">
                  <Switch
                    checked={floatingOrb.autoEnter}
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
                    onChange={(enabled) => void setFloatingOrbEnabled(enabled).catch(() => undefined)}
                    label="常驻桌面悬浮球"
                  />
                </Row>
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
                  </SubRows>
                </Reveal>
              </Group>
            )}
          </CrossSlide>
        </>
      }
      footer={<SimpleReadinessFoot />}
      stage={
        <CrossSlide
          activeKey={demoKind}
          direction={demoDir}
          layout="fill"
          className="h-full w-full"
          panelClassName="items-center justify-center"
          surfaceClassName="bg-[var(--color-bg-stage)]"
        >
          <div className="w-full max-w-[620px]">
            <FeatureDemo
              className="fd-simple"
              kind={demoKind}
              keyLabel={shortcutLabel || undefined}
              hold={pressHoldMode}
              interactive
              phase={dictationPhase}
              liveText={dictationLiveText}
            />
          </div>
        </CrossSlide>
      }
      />
      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} title="本地规则" showToggle />
      <QuickSnippetsModal open={snippetsModalOpen} onClose={() => setSnippetsModalOpen(false)} title="快捷短语" showToggle />
      <PersonaModal open={personaModalOpen} onClose={() => setPersonaModalOpen(false)} />
      {contextToggle.modal}
    </>
  );
}


/** 4. 更多功能：与语音输入一致的「左 368px 顶部 3 切换配置 + 右动画演示舞台」（翻译输入 / 选区编辑 / 智能助手）。 */
export function SimpleMore() {
  const action = useUiStore((s) => s.assistantAction);
  const setAction = useUiStore((s) => s.setAssistantAction);
  const [featureDir, setFeatureDir] = useState<SlideDirection>(0);
  const bindings = useCachedQuery(shortcutBindingsQuery);

  const selectAction = (next: AssistantActionKey) => {
    if (next === action) return;
    const prevIdx = SIMPLE_MORE_FEATURES.findIndex((item) => item.key === action);
    const nextIdx = SIMPLE_MORE_FEATURES.findIndex((item) => item.key === next);
    setFeatureDir(nextIdx > prevIdx ? 1 : -1);
    setAction(next);
  };

  const binding = bindings.data?.find((entry) => entry.target.kind === "assistant" && entry.target.action === action);
  const current = SIMPLE_MORE_FEATURES.find((item) => item.key === action) ?? SIMPLE_MORE_FEATURES[0];

  return (
    <SimpleSplit
      controls={
        <>
          <div
            role="tablist"
            aria-label="更多功能切换"
            className="grid h-[32px] w-full grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
          >
            {SIMPLE_MORE_FEATURES.map((item) => {
              const active = action === item.key;
              return (
                <button
                  key={item.key}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => selectAction(item.key)}
                  className={cn(
                    "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12px] transition-colors duration-[var(--dur-base)]",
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

          <CrossSlide
            activeKey={action}
            direction={featureDir}
            layout="flow"
            surfaceClassName="bg-[var(--color-bg)]"
          >
            <SimpleAssistantControls action={action} />
          </CrossSlide>
        </>
      }
      footer={<SimpleReadinessFoot />}
      stage={
        <CrossSlide
          activeKey={current.demo}
          direction={featureDir}
          layout="fill"
          className="h-full w-full"
          panelClassName="items-center justify-center"
          surfaceClassName="bg-[var(--color-bg-stage)]"
        >
          <div className="w-full max-w-[620px]">
            <FeatureDemo
              className="fd-simple"
              kind={current.demo}
              keyLabel={(binding && shortcutLabel(binding)) || undefined}
              hold={binding?.triggerMode === "pressHold"}
            />
          </div>
        </CrossSlide>
      }
    />
  );
}
