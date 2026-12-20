import { useEffect, useRef, useState } from "react";
import { AudioLines, ChevronLeft, ChevronRight, CircleAlert, Languages, MessageCircleQuestion, Mic, PencilLine, Sparkles } from "lucide-react";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { Button } from "@/components/ui/Button";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Reveal, Row, SliderRow, SubRows } from "@/components/ui/Group";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Modal } from "@/components/ui/Modal";
import { ScrollFade } from "@/components/ui/ScrollFade";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { useT } from "@/i18n";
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
import { useLiveInterpretStore } from "@/store/useLiveInterpretStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useUiStore, type AssistantActionKey } from "@/store/useUiStore";
import { AsrModelRow, IndicatorPositionRow, IndicatorWaveformRow, MicRow, MuteSystemAudioRow, RapidClickRow, ShortcutRows } from "@/views/dictation/DictationSections";
import { PersonaModal } from "@/views/CustomizationView";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { QuickSnippetsModal } from "@/views/QuickSnippetsPanel";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { AutoIntentRow, SmartLlmRow } from "@/views/smart-text/ModelRows";
import { useActiveAppContextToggle } from "@/features/models/OnlineScreenNoticeModal";
import { SimpleAssistantControls } from "@/views/VoiceAssistantPanel";
import { LiveInterpretControls, LiveInterpretStage } from "@/views/assistant/LiveInterpretPanel";
import { SimpleSplit } from "./SimpleSplit";

type SimpleDictFeature = "dictate" | "polish" | "orb";

const DICTATION_SCENES = ["dictationRealtime", "dictationFile"];

const SIMPLE_DICT_FEATURE_META: Array<{
  key: SimpleDictFeature;
  labelKey: "onboarding.simple.dict.tab.dictate" | "onboarding.simple.dict.tab.polish" | "onboarding.simple.dict.tab.orb";
  icon: React.ReactNode;
}> = [
  { key: "dictate", labelKey: "onboarding.simple.dict.tab.dictate", icon: <Mic className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "polish", labelKey: "onboarding.simple.dict.tab.polish", icon: <Sparkles className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden /> },
  { key: "orb", labelKey: "onboarding.simple.dict.tab.orb", icon: <FloatingOrbIcon className="h-3.5 w-3.5" strokeWidth={1.8} /> },
];

const SIMPLE_MORE_FEATURE_META: Array<{
  key: AssistantActionKey;
  labelKey: "onboarding.simple.more.tab.translate" | "onboarding.simple.more.tab.edit" | "onboarding.simple.more.tab.ask" | "onboarding.simple.more.tab.liveInterpret";
  descKey: "onboarding.simple.more.desc.translate" | "onboarding.simple.more.desc.edit" | "onboarding.simple.more.desc.ask" | "onboarding.simple.more.desc.liveInterpret";
  icon: React.ReactNode;
  compactIcon: React.ReactNode;
  demo?: FeatureDemoKind;
}> = [
  {
    key: "translateSpeech",
    labelKey: "onboarding.simple.more.tab.translate",
    descKey: "onboarding.simple.more.desc.translate",
    icon: <Languages className="h-[18px] w-[18px]" strokeWidth={1.75} aria-hidden />,
    compactIcon: <Languages className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />,
    demo: "translate",
  },
  {
    key: "editSelection",
    labelKey: "onboarding.simple.more.tab.edit",
    descKey: "onboarding.simple.more.desc.edit",
    icon: <PencilLine className="h-[18px] w-[18px]" strokeWidth={1.75} aria-hidden />,
    compactIcon: <PencilLine className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />,
    demo: "edit",
  },
  {
    key: "ask",
    labelKey: "onboarding.simple.more.tab.ask",
    descKey: "onboarding.simple.more.desc.ask",
    icon: <MessageCircleQuestion className="h-[18px] w-[18px]" strokeWidth={1.75} aria-hidden />,
    compactIcon: <MessageCircleQuestion className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />,
    demo: "ask",
  },
  {
    key: "liveInterpret",
    labelKey: "onboarding.simple.more.tab.liveInterpret",
    descKey: "onboarding.simple.more.desc.liveInterpret",
    icon: <AudioLines className="h-[18px] w-[18px]" strokeWidth={1.75} aria-hidden />,
    compactIcon: <AudioLines className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />,
  },
];

function SimpleReadinessFoot() {
  const t = useT();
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
        {t("onboarding.simple.status.ready")}
      </div>
    );
  }

  return (
    <>
      <div className="flex min-h-6 items-center justify-between gap-2 text-xs text-[var(--color-fg)]">
        <span className="flex min-w-0 items-center gap-1.5">
          <CircleAlert className="h-3.5 w-3.5 flex-none text-[var(--color-warn)]" aria-hidden />
          <span role="status" className="truncate">
            {failed
              ? t("onboarding.simple.status.checkFailed")
              : pending > 0
                ? t("onboarding.simple.status.pendingCount", { count: pending })
                : modelIssue}
          </span>
        </span>
        {(failed || pending > 0) && (
          <Button size="sm" onClick={() => setDetailOpen(true)}>{t("onboarding.simple.status.view")}</Button>
        )}
      </div>
      <Modal
        open={detailOpen}
        onClose={() => setDetailOpen(false)}
        title={t("onboarding.simple.status.modalTitle")}
        padded={false}
        className="max-w-xl"
        bodyClassName="py-1"
      >
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

/** 1. 语音输入：左栏可调宽顶对齐配置 + 底就绪状态 | 右纯净单一演示动画（可点击气泡原地试说）。 */
export function SimpleDictation() {
  const t = useT();
  const [feature, setFeature] = useState<SimpleDictFeature>("dictate");
  const [featureDir, setFeatureDir] = useState<SlideDirection>(0);
  const [rulesModalOpen, setRulesModalOpen] = useState(false);
  const [snippetsModalOpen, setSnippetsModalOpen] = useState(false);
  const [personaModalOpen, setPersonaModalOpen] = useState(false);

  const polishLevelOptions: TabItem<PolishLevel>[] = [
    { key: "light", label: t("onboarding.prefs.polishLevel.light") },
    { key: "medium", label: t("onboarding.prefs.polishLevel.medium") },
    { key: "high", label: t("onboarding.prefs.polishLevel.high") },
  ];

  const selectFeature = (next: SimpleDictFeature) => {
    if (next === feature) return;
    const prevIdx = SIMPLE_DICT_FEATURE_META.findIndex((item) => item.key === feature);
    const nextIdx = SIMPLE_DICT_FEATURE_META.findIndex((item) => item.key === next);
    setFeatureDir(nextIdx > prevIdx ? 1 : -1);
    setFeature(next);
  };

  const shortcutLabel = useDictationStore((s) => s.shortcutLabel);
  const pressHoldMode = useDictationStore((s) => s.pressHoldMode);
  const dictationPhase = useDictationStore((s) => s.phase);
  const dictationLiveText = useDictationStore((s) => s.liveText);

  const prefs = useDictPrefs((s) => s.prefs);
  const patchDict = useDictPrefs((s) => s.patch);
  const contextToggle = useActiveAppContextToggle(t("onboarding.prefs.screenContext.title"));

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
    <span role="alert" className="text-[var(--color-err)]">
      {t("onboarding.simple.orb.gestureError", { error: mouseGestureError })}
    </span>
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
            aria-label={t("onboarding.simple.dict.tabsLabel")}
            className="grid h-[32px] w-full grid-cols-3 gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
          >
            {SIMPLE_DICT_FEATURE_META.map((item) => {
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
                  <span className="truncate">{t(item.labelKey)}</span>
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
                <MuteSystemAudioRow />
                <IndicatorPositionRow />
                <IndicatorWaveformRow />
              </Group>
            )}

            {feature === "polish" && (
              <div className="flex flex-col gap-6">
                <Group>
                  <Row
                    label={t("onboarding.simple.polish.enable")}
                    hint={t("onboarding.simple.polish.enableHint")}
                  >
                    <Switch
                      checked={prefs.smartProcessingEnabled}
                      onChange={(value) => void patchDict({ smartProcessingEnabled: value })}
                      label={t("onboarding.simple.polish.enable")}
                    />
                  </Row>
                  <Reveal open={prefs.smartProcessingEnabled}>
                    <SubRows>
                      <SmartLlmRow label={t("onboarding.simple.polish.model")} />
                      <Row
                        label={t("onboarding.simple.polish.level")}
                        hint={t("onboarding.simple.polish.levelHint")}
                      >
                        <Tabs<PolishLevel>
                          variant="view"
                          ariaLabel={t("onboarding.simple.polish.level")}
                          tabs={polishLevelOptions}
                          active={activePolishLevel}
                          onChange={setAllPolishLevel}
                        />
                      </Row>
                      <Row
                        label={t("onboarding.prefs.screenContext.title")}
                        hint={t("onboarding.simple.polish.screenContextHint")}
                      >
                        <Switch
                          checked={prefs.activeAppContextEnabled}
                          onChange={contextToggle.toggle}
                          label={t("onboarding.prefs.screenContext.title")}
                        />
                      </Row>
                      <Reveal open={prefs.activeAppContextEnabled}>
                        <SubRows>
                          <Row
                            label={t("onboarding.prefs.redaction.title")}
                            hint={t("onboarding.simple.polish.redactionHint")}
                          >
                            <Switch
                              checked={prefs.activeAppContextRedactionEnabled}
                              onChange={(value) => void patchDict({ activeAppContextRedactionEnabled: value })}
                              label={t("onboarding.prefs.redaction.title")}
                            />
                          </Row>
                        </SubRows>
                      </Reveal>
                    </SubRows>
                  </Reveal>
                </Group>

                <Group title={t("onboarding.simple.rules.groupTitle")}>
                  <Row
                    label={t("onboarding.simple.rules.persona")}
                    hint={t("onboarding.simple.rules.personaHint")}
                  >
                    <Button
                      size="sm"
                      variant="text"
                      onClick={() => setPersonaModalOpen(true)}
                      className="pr-1.5 text-[var(--color-fg-muted)]"
                    >
                      <span>{t("onboarding.simple.rules.personaAction")}</span>
                      <ChevronRight className="h-3.5 w-3.5 opacity-60" strokeWidth={1.75} aria-hidden />
                    </Button>
                  </Row>
                  <Row
                    label={t("onboarding.simple.rules.localRules")}
                    hint={t("onboarding.simple.rules.localRulesHint")}
                  >
                    <Button
                      size="sm"
                      variant="text"
                      onClick={() => setRulesModalOpen(true)}
                      className="pr-1.5"
                    >
                      <span className={prefs.localRulesEnabled ? "text-[var(--color-accent-text)]" : "text-[var(--color-fg-muted)]"}>
                        {prefs.localRulesEnabled ? t("onboarding.simple.state.on") : t("onboarding.simple.state.off")}
                      </span>
                      <ChevronRight className="h-3.5 w-3.5 text-[var(--color-fg-muted)] opacity-60" strokeWidth={1.75} aria-hidden />
                    </Button>
                  </Row>
                  <Row
                    label={t("onboarding.simple.rules.snippets")}
                    hint={isMacOS
                      ? t("onboarding.simple.rules.snippetsHintMac")
                      : t("onboarding.simple.rules.snippetsHintWin")}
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
                              ? t("onboarding.simple.state.off")
                              : activeCount > 0
                                ? t("onboarding.simple.rules.snippetsCount", { count: activeCount })
                                : t("onboarding.simple.rules.snippetsAdd")}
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
                  label={t("onboarding.simple.orb.shake")}
                  hint={t("onboarding.simple.orb.shakeHint")}
                  message={!errorOnRapidClick ? gestureErrorMessage : undefined}
                >
                  <Switch
                    checked={mouseGesture.enabled}
                    onChange={(enabled) => void updateMouseGesture({ enabled }).catch(() => undefined)}
                    label={t("onboarding.simple.orb.shake")}
                  />
                </Row>
                <Reveal open={mouseGesture.enabled}>
                  <SubRows>
                    <SliderRow
                      label={t("onboarding.simple.orb.sensitivity")}
                      hint={t("onboarding.simple.orb.sensitivityHint")}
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
                    <Row
                      label={t("onboarding.simple.orb.afterSummon")}
                      hint={t("onboarding.simple.orb.afterSummonHint")}
                    >
                      <Tabs<"confirm" | "direct">
                        variant="view"
                        ariaLabel={t("onboarding.simple.orb.afterSummon")}
                        tabs={[
                          { key: "confirm", label: t("onboarding.simple.orb.modeConfirm") },
                          { key: "direct", label: t("onboarding.simple.orb.modeDirect") },
                        ]}
                        active={mouseGesture.mode}
                        onChange={(mode) => void updateMouseGesture({ mode }).catch(() => undefined)}
                      />
                    </Row>
                  </SubRows>
                </Reveal>
                <Row
                  label={t("onboarding.simple.orb.autoEnter")}
                  hint={t("onboarding.simple.orb.autoEnterHint")}
                >
                  <Switch
                    checked={floatingOrb.autoEnter}
                    onChange={(enabled) => void setFloatingOrbAutoEnter(enabled).catch(() => undefined)}
                    label={t("onboarding.simple.orb.autoEnter")}
                  />
                </Row>
                <Row
                  label={t("onboarding.simple.orb.alwaysOn")}
                  hint={t("onboarding.simple.orb.alwaysOnHint")}
                  message={floatingOrbError && (
                    <span role="alert" className="text-[var(--color-err)]">
                      {t("onboarding.simple.orb.saveError", { error: floatingOrbError })}
                    </span>
                  )}
                >
                  <Switch
                    checked={floatingOrb.enabled}
                    onChange={(enabled) => void setFloatingOrbEnabled(enabled).catch(() => undefined)}
                    label={t("onboarding.simple.orb.alwaysOn")}
                  />
                </Row>
                <Reveal open={floatingOrb.enabled}>
                  <SubRows>
                    <SliderRow
                      label={t("onboarding.simple.orb.size")}
                      min={FLOATING_ORB_SIZE_PERCENT_RANGE.min}
                      max={FLOATING_ORB_SIZE_PERCENT_RANGE.max}
                      step={1}
                      defaultValue={DEFAULT_FLOATING_ORB_APPEARANCE.sizePercent}
                      value={floatingOrb.sizePercent}
                      format={(value) => `${value}%`}
                      onChange={(sizePercent) => void updateFloatingOrbAppearance({ sizePercent }).catch(() => undefined)}
                    />
                    <SliderRow
                      label={t("onboarding.simple.orb.opacity")}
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
      <LocalRulesModal
        open={rulesModalOpen}
        onClose={() => setRulesModalOpen(false)}
        title={t("onboarding.simple.rules.localRules")}
        showToggle
      />
      <QuickSnippetsModal
        open={snippetsModalOpen}
        onClose={() => setSnippetsModalOpen(false)}
        title={t("onboarding.simple.rules.snippets")}
        showToggle
      />
      <PersonaModal open={personaModalOpen} onClose={() => setPersonaModalOpen(false)} />
      {contextToggle.modal}
    </>
  );
}


/** 4. 更多功能：首屏展示可扩展的功能卡片网格，点击卡片再进入对应的「左配置 + 右舞台」详情页。 */
export function SimpleMore() {
  const t = useT();
  const opened = useUiStore((s) => s.simpleMoreFeature);
  const openFeature = useUiStore((s) => s.openSimpleMoreFeature);
  const bindings = useCachedQuery(shortcutBindingsQuery);
  const liveInterpretPhase = useLiveInterpretStore((s) => s.runtime.phase);
  const liveInterpretModels = useLiveInterpretStore((s) => s.models);
  const liveInterpretModelsLoaded = useLiveInterpretStore((s) => s.modelsLoaded);
  const refreshLiveInterpretModels = useLiveInterpretStore((s) => s.refreshModels);
  const refreshLiveInterpretRuntime = useLiveInterpretStore((s) => s.refreshRuntime);

  const [prevOpened, setPrevOpened] = useState<AssistantActionKey | null>(opened);
  const [navDir, setNavDir] = useState<SlideDirection>(0);
  if (opened !== prevOpened) {
    setNavDir(opened ? 1 : -1);
    setPrevOpened(opened);
  }

  useEffect(() => {
    if (opened !== null) return;
    void refreshLiveInterpretModels();
    void refreshLiveInterpretRuntime();
  }, [opened, refreshLiveInterpretModels, refreshLiveInterpretRuntime]);

  const current = opened
    ? (SIMPLE_MORE_FEATURE_META.find((item) => item.key === opened) ?? SIMPLE_MORE_FEATURE_META[0])
    : null;
  const binding = opened && opened !== "liveInterpret"
    ? bindings.data?.find((entry) => entry.target.kind === "assistant" && entry.target.action === opened)
    : undefined;
  const liveInterpretActive = liveInterpretPhase === "running" || liveInterpretPhase === "starting";

  return (
    <CrossSlide
      activeKey={opened ?? "__hub__"}
      direction={navDir}
      layout="fill"
      className="h-full w-full"
      surfaceClassName="bg-[var(--color-bg)]"
    >
      {!opened || !current ? (
        <ScrollFade
          className="h-full w-full"
          viewportClassName="px-7 py-8 md:px-10 md:py-9"
        >
          <div className="mx-auto w-full max-w-[820px]">
            <header>
              <h1 className="text-[18px] font-semibold tracking-tight text-[var(--color-fg)]">
                {t("onboarding.simple.more.hubTitle")}
              </h1>
              <p className="mt-1 text-[12.5px] text-[var(--color-fg-subtle)]">
                {t("onboarding.simple.more.hubSubtitle")}
              </p>
            </header>

            <div className="mt-6 grid grid-cols-1 gap-3.5 sm:grid-cols-2">
              {SIMPLE_MORE_FEATURE_META.map((item) => {
                const itemBinding = item.key === "liveInterpret"
                  ? undefined
                  : bindings.data?.find((entry) => entry.target.kind === "assistant" && entry.target.action === item.key);
                const keyBadge = itemBinding ? shortcutLabel(itemBinding) : "";
                const showLiveBadge = item.key === "liveInterpret" && liveInterpretActive;
                const showPluginBadge = item.key === "liveInterpret" && !liveInterpretActive && liveInterpretModelsLoaded && liveInterpretModels.length === 0;

                return (
                  <button
                    key={item.key}
                    type="button"
                    onClick={() => openFeature(item.key)}
                    className={cn(
                      "group flex min-h-[136px] cursor-pointer flex-col justify-between rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] p-5 text-left transition-colors duration-[var(--dur-base)]",
                      "hover:border-[var(--color-line-strong)] hover:bg-[var(--color-surface-hover)]",
                      "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                    )}
                  >
                    <div className="flex w-full items-center justify-between gap-2">
                      <span className="inline-flex h-9 w-9 flex-none items-center justify-center rounded-[var(--radius-sm)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] text-[var(--color-accent-text)]">
                        {item.icon}
                      </span>
                      <div className="flex items-center gap-2">
                        {keyBadge && (
                          <span className="rounded-[var(--radius-xs)] border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 py-0.5 font-mono text-[11px] font-medium text-[var(--color-fg-muted)]">
                            {keyBadge}
                          </span>
                        )}
                        {showLiveBadge && (
                          <span className="inline-flex items-center gap-1.5 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-ok)_12%,transparent)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-ok)]">
                            <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-ok)]" aria-hidden />
                            {t("onboarding.simple.more.badge.running")}
                          </span>
                        )}
                        {showPluginBadge && (
                          <span className="rounded-[var(--radius-xs)] border border-[var(--color-line)] bg-[var(--color-bg)] px-1.5 py-0.5 text-[11px] text-[var(--color-fg-subtle)]">
                            {t("onboarding.simple.more.badge.needsPlugin")}
                          </span>
                        )}
                        <ChevronRight
                          className="h-4 w-4 text-[var(--color-fg-faint)] transition-transform duration-[var(--dur-fast)] group-hover:translate-x-0.5 group-hover:text-[var(--color-fg-muted)]"
                          strokeWidth={1.75}
                          aria-hidden
                        />
                      </div>
                    </div>

                    <div className="mt-4">
                      <h2 className="text-[14.5px] font-semibold tracking-tight text-[var(--color-fg)]">
                        {t(item.labelKey)}
                      </h2>
                      <p className="mt-1 text-[12.5px] leading-[1.55] text-[var(--color-fg-muted)]">
                        {t(item.descKey)}
                      </p>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>
        </ScrollFade>
      ) : (
        <SimpleSplit
          controls={
            <>
              <div className="flex items-center justify-between gap-2 pb-1">
                <button
                  type="button"
                  onClick={() => openFeature(null)}
                  className="inline-flex h-[28px] -ml-1.5 cursor-pointer items-center gap-1 rounded-[var(--radius-sm)] px-1.5 text-[12.5px] font-medium text-[var(--color-fg-muted)] transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
                >
                  <ChevronLeft className="h-4 w-4" strokeWidth={1.8} aria-hidden />
                  <span>{t("onboarding.simple.more.back")}</span>
                </button>
                <div className="flex min-w-0 items-center gap-1.5 text-[13px] font-semibold text-[var(--color-fg)]">
                  <span className="flex-none text-[var(--color-accent-text)]">{current.compactIcon}</span>
                  <span className="truncate">{t(current.labelKey)}</span>
                </div>
              </div>

              {opened === "liveInterpret" ? (
                <LiveInterpretControls simple />
              ) : (
                <SimpleAssistantControls action={opened} />
              )}
            </>
          }
          footer={<SimpleReadinessFoot />}
          stage={
            opened === "liveInterpret" ? (
              <LiveInterpretStage />
            ) : (
              <div className="w-full max-w-[620px]">
                <FeatureDemo
                  className="fd-simple"
                  kind={current.demo ?? "translate"}
                  keyLabel={(binding && shortcutLabel(binding)) || undefined}
                  hold={binding?.triggerMode === "pressHold"}
                />
              </div>
            )
          }
        />
      )}
    </CrossSlide>
  );
}
