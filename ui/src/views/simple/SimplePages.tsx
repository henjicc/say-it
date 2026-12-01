import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { CircleAlert, ClipboardPaste, Download, FileAudio, Languages, MessageCircleQuestion, Mic, PencilLine, Sparkles, Trash2, Upload, X } from "lucide-react";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { AiOptimizeButton } from "@/components/transcription/AiOptimizeButton";
import { ExportMenuButton } from "@/components/transcription/ExportMenuButton";
import { LocalOptimizeButton } from "@/components/transcription/LocalOptimizeButton";
import { SubtitleEditor } from "@/components/transcription/SubtitleEditor";
import { TimelineWeaveLoader } from "@/components/transcription/TimelineWeaveLoader";
import { Button } from "@/components/ui/Button";
import { ColorInput } from "@/components/ui/ColorInput";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { Group, Reveal, Row, ROW_CONTROL_W, SliderRow, SubRows } from "@/components/ui/Group";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_OPACITY_RANGE,
  FLOATING_ORB_SIZE_PERCENT_RANGE,
} from "@/floating-orb/interaction";
import { supportsAlignmentTimestamps } from "@/features/asr/modelOptions";
import { isVolcengineFileModel, useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { useAsrUsageIssue } from "@/features/models/usage";
import { hideSubtitlePreview, showSubtitlePreview, toggleSubtitles } from "@/features/subtitles/controller";
import {
  cancelAlignment,
  cancelTranscription,
  currentCustomTerms,
  exportTranscriptionFile,
  openProviderSettings,
  pickScriptFile,
  splitScriptLines,
  startAlignment,
  startTranscription,
  updateSubtitleFormat,
} from "@/features/transcription/controller";
import {
  fileRecognitionIssue,
  formatSize,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import { applyLocalRulesToPlainText } from "@/features/transcription/localOptimize";
import { plainText, speakerText, type ExportFormat } from "@/features/transcription/subtitles";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { useTranslationLanguageOptions } from "@/features/translation/languages";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { shortcutLabel } from "@/features/dictation/hotkeys";
import { shortcutBindingsQuery } from "@/features/hotkeys/catalog";
import { useCustomizationStore } from "@/store/useCustomizationStore";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useSubtitleStore, type SubtitleAnchor } from "@/store/useSubtitleStore";
import { notify, notifyError } from "@/store/useToastStore";
import { useTranscriptionStore, type AlignResultView } from "@/store/useTranscriptionStore";
import { useUiStore, type AssistantActionKey } from "@/store/useUiStore";
import { AsrModelRow, MicRow, ShortcutRows } from "@/views/dictation/DictationSections";
import { HotwordsModal } from "@/views/CustomizationView";
import { LocalRulesModal } from "@/views/LocalRulesPanel";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow, SubtitleModeRow, SubtitleSourceRow } from "@/views/subtitles/SubtitleSections";
import { useSubtitlePreviewLifecycle } from "@/views/subtitles/SubtitlesPage";
import { TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";
import { SimpleAssistantControls } from "@/views/VoiceAssistantPanel";
import { SubtitleLivePreview } from "./SubtitleLivePreview";

export { SimpleSettings } from "./SimpleSettings";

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
  { key: "ask", label: "语音助手", icon: <MessageCircleQuestion className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />, demo: "ask" },
];

const SUBTITLE_SWATCHES = [
  { id: "obsidian", label: "纯黑高对比", bg: "#05070a", fg: "#ffffff" },
  { id: "slate", label: "深蓝灰", bg: "#0f172a", fg: "#f8fafc" },
  { id: "light", label: "浅色底", bg: "#ffffff", fg: "#0f172a" },
  { id: "cinema", label: "黑底黄字", bg: "#05070a", fg: "#fde047" },
] as const;

const SIMPLE_LEFT_PANE_STYLE = { "--row-control-w": "14.5rem" } as CSSProperties;

/**
 * 简单模式统一双栏容器：
 * 左栏固定 368px「顶部对齐配置 + 底部固定主操作锚点」，右栏为纯净无废话舞台画布。
 */
function SimpleSplit({
  controls,
  footer,
  stage,
  stageClassName,
}: {
  controls: React.ReactNode;
  footer?: React.ReactNode;
  stage: React.ReactNode;
  stageClassName?: string;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto md:flex-row md:overflow-hidden">
      <div
        style={SIMPLE_LEFT_PANE_STYLE}
        className="flex w-full flex-none flex-col border-b border-[var(--color-line)] bg-[var(--color-bg)] md:w-[368px] md:border-r md:border-b-0"
      >
        <div className="flex min-h-0 flex-1 flex-col justify-start gap-[22px] overflow-x-hidden px-[22px] pt-5 pb-4 md:overflow-y-auto">
          {controls}
        </div>
        {footer && (
          <div className="flex flex-none flex-col gap-2 px-[22px] pt-3.5 pb-[18px]">
            {footer}
          </div>
        )}
      </div>
      <div
        className={cn(
          "relative flex min-w-0 flex-1 flex-col items-center justify-center overflow-hidden bg-[var(--color-bg-stage)] px-8 py-7",
          stageClassName,
        )}
      >
        {stage}
      </div>
    </div>
  );
}

function SimpleReadinessFoot() {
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
  const [hotwordsModalOpen, setHotwordsModalOpen] = useState(false);
  const hotwordCount = useCustomizationStore((s) => s.prefs.hotwords.length);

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

  const floatingOrb = useFloatingOrbStore((s) => s.settings);
  const floatingOrbError = useFloatingOrbStore((s) => s.error);
  const setFloatingOrbEnabled = useFloatingOrbStore((s) => s.setEnabled);
  const setFloatingOrbAutoEnter = useFloatingOrbStore((s) => s.setAutoEnter);
  const updateFloatingOrbAppearance = useFloatingOrbStore((s) => s.updateAppearance);

  const mouseGesture = useMouseGestureStore((s) => s.settings);
  const mouseGestureError = useMouseGestureStore((s) => s.error);
  const updateMouseGesture = useMouseGestureStore((s) => s.update);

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
                <AsrModelRow />
                <MicRow />
                <Row
                  label="热词词库"
                  hint="添加容易听错的人名、品牌名或专业术语，提高语音输入与录音转写准确率。"
                >
                  {hotwordCount > 0 && (
                    <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{hotwordCount} 词</span>
                  )}
                  <Button size="sm" variant="text" onClick={() => setHotwordsModalOpen(true)}>
                    管理
                  </Button>
                </Row>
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
                  </SubRows>
                </Reveal>
                <Row
                  label="本地规则"
                  hint="按自定义替换与正则规则清理语气词、口吃和标点。可与智能润色同时开启，润色后再执行确定性兜底。"
                >
                  <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                    管理
                  </Button>
                  <Switch
                    checked={prefs.localRulesEnabled}
                    onChange={(value) => void patchDict({ localRulesEnabled: value })}
                    label="本地规则"
                  />
                </Row>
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
                    onChange={(enabled) => void updateMouseGesture({ enabled }).catch(() => undefined)}
                    label="晃动鼠标唤出"
                  />
                </Row>
                <Reveal open={mouseGesture.enabled}>
                  <SubRows>
                    <Row label="晃动后" hint="弹出悬浮球：先在光标旁浮现悬浮球，点击后开始；直接开始：晃动后立刻开始听写。">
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
      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
      <HotwordsModal open={hotwordsModalOpen} onClose={() => setHotwordsModalOpen(false)} />
    </>
  );
}

/** 2. 实时字幕：左 368px 顶对齐配置 + 底固定主按钮 | 右按用户真实屏幕比例与缩放 1:1 渲染的预览舞台。 */
export function SimpleSubtitles({ active = true }: { active?: boolean } = {}) {
  useSubtitlePreviewLifecycle(active);
  const { prefs, running, previewActive, shortcutLabel, patch } = useSubtitleStore();
  const { targetOptions } = useTranslationLanguageOptions(prefs.translationSourceLang, prefs.translationTargetLang);

  const switchToQuick = () => {
    if (previewActive) void hideSubtitlePreview();
  };
  const switchToReal = () => {
    if (!running && !previewActive) void showSubtitlePreview(prefs);
  };

  return (
    <SimpleSplit
      controls={
        <>
          <Group title="识别">
            <SubtitleSourceRow />
            <SubtitleAsrRow />
            <Row label="双语翻译" hint="每句话识别完成后自动翻译并同步显示译文。">
              <Switch
                checked={prefs.translationEnabled}
                onChange={(translationEnabled) => patch({ translationEnabled })}
                label="双语翻译"
              />
            </Row>
            <Reveal open={prefs.translationEnabled}>
              <SubRows>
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
              </SubRows>
            </Reveal>
          </Group>

          <Group title="样式">
            <SubtitleModeRow />
            <Reveal open={prefs.mode === "scroll"}>
              <SubRows>
                <SliderRow
                  label="显示行数"
                  min={1}
                  max={4}
                  step={1}
                  defaultValue={2}
                  value={prefs.lineCount}
                  format={(v) => `${v} 行`}
                  onChange={(lineCount) => patch({ lineCount })}
                />
              </SubRows>
            </Reveal>
            <Row label="位置">
              <Tabs<SubtitleAnchor>
                variant="view"
                ariaLabel="位置"
                tabs={[
                  { key: "bottom", label: "底部" },
                  { key: "top", label: "顶部" },
                ]}
                active={prefs.anchor === "top" ? "top" : "bottom"}
                onChange={(anchor) => patch({ anchor })}
              />
            </Row>
            <SliderRow
              label="位置偏移"
              min={-17}
              max={20}
              step={0.5}
              defaultValue={6}
              value={prefs.offsetYPercent}
              format={(v) => `${v.toFixed(1)}%`}
              onChange={(offsetYPercent) => patch({ offsetYPercent })}
            />
            <SliderRow
              label="字号"
              min={1.5}
              max={6}
              step={0.1}
              defaultValue={2.6}
              value={prefs.fontSizePercent}
              format={(v) => `${v.toFixed(1)}%`}
              onChange={(fontSizePercent) => patch({ fontSizePercent })}
            />
            <SliderRow
              label="字幕宽度"
              min={20}
              max={70}
              step={1}
              defaultValue={46}
              value={prefs.widthPercent}
              format={(v) => `${v}%`}
              onChange={(widthPercent) => patch({ widthPercent })}
            />
            <SliderRow
              label="背景不透明"
              min={0}
              max={100}
              step={1}
              defaultValue={72}
              value={prefs.backgroundOpacity}
              format={(v) => `${v}%`}
              onChange={(backgroundOpacity) => patch({ backgroundOpacity })}
            />
            <SliderRow
              label="圆角"
              min={0}
              max={36}
              step={1}
              defaultValue={18}
              value={prefs.rounded}
              format={(v) => `${v}px`}
              onChange={(rounded) => patch({ rounded })}
            />
            <Row label="配色预设">
              <div className="flex items-center gap-1.5">
                {SUBTITLE_SWATCHES.map((swatch) => {
                  const selected =
                    prefs.backgroundColor.toLowerCase() === swatch.bg.toLowerCase() &&
                    prefs.textColor.toLowerCase() === swatch.fg.toLowerCase();
                  return (
                    <button
                      key={swatch.id}
                      type="button"
                      title={swatch.label}
                      aria-label={swatch.label}
                      aria-pressed={selected}
                      onClick={() => patch({ backgroundColor: swatch.bg, textColor: swatch.fg })}
                      className={cn(
                        "grid h-6 w-7 cursor-pointer place-items-center rounded-[5px] border text-[11px] font-bold transition-transform hover:-translate-y-px focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                        selected ? "border-[var(--color-accent)] ring-2 ring-[var(--accent-soft)]" : "border-[var(--color-line-strong)]",
                      )}
                      style={{ backgroundColor: swatch.bg, color: swatch.fg }}
                    >
                      A
                    </button>
                  );
                })}
              </div>
            </Row>
            <Row label="自定义颜色">
              <div className="flex items-center gap-3">
                <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                  <span>字体</span>
                  <ColorInput
                    value={prefs.textColor}
                    onChange={(textColor) => patch({ textColor })}
                    label="字体颜色"
                    className="h-6 w-6 p-0.5"
                  />
                </label>
                <label className="flex items-center gap-1.5 text-xs text-[var(--color-fg-muted)]">
                  <span>背景</span>
                  <ColorInput
                    value={prefs.backgroundColor}
                    onChange={(backgroundColor) => patch({ backgroundColor })}
                    label="背景颜色"
                    className="h-6 w-6 p-0.5"
                  />
                </label>
              </div>
            </Row>
            <Row label="位移动画" hint="字幕新增文字、切换或滚动时的平滑滑动过渡。">
              <Switch
                checked={prefs.motionEnabled}
                onChange={(motionEnabled) => patch({ motionEnabled })}
                label="位移动画"
              />
            </Row>
            <Row label="淡入动画" hint="新识别出的文字渐显出现。">
              <Switch
                checked={prefs.fadeEnabled}
                onChange={(fadeEnabled) => patch({ fadeEnabled })}
                label="淡入动画"
              />
            </Row>
          </Group>
        </>
      }
      footer={
        <Button
          variant={running ? "danger" : "primary"}
          onClick={toggleSubtitles}
          className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
        >
          <span>{running ? "停止字幕" : "开始字幕"}</span>
          {shortcutLabel && (
            <span className="ml-1 rounded-[4px] bg-white/18 px-1.5 py-0.5 font-mono text-[11px] font-normal">
              {shortcutLabel}
            </span>
          )}
        </Button>
      }
      stage={
        <SubtitleLivePreview
          active={active}
          prefs={prefs}
          running={running}
          previewActive={previewActive}
          onSwitchQuick={switchToQuick}
          onSwitchReal={switchToReal}
        />
      }
    />
  );
}

/** 3. 录音转写：左 368px 文件与转写设置 + 底主按钮 | 右无套卡波形字幕/文本工作台。 */
export function SimpleTranscription({ active = true }: { active?: boolean } = {}) {
  useModelCatalogRevision();
  const { hasApiKey } = useTranscriptionSettings();
  const {
    params,
    subtitleFormat,
    selectedFile,
    jobId,
    stage,
    statusText,
    errorMessage,
    result,
    editorCues,
    scriptText,
    alignJobId,
    alignStage,
    alignStatusText,
    alignErrorMessage,
    alignEditorCues,
    alignResultView,
    setParams,
    setSelectedFile,
    setScriptText,
    setAudioPauses,
    setRuntime,
  } = useTranscriptionStore();
  const localRules = useDictPrefs((s) => s.prefs.localRules);
  const [scriptModalOpen, setScriptModalOpen] = useState(false);
  const [scriptError, setScriptError] = useState("");
  const [rulesModalOpen, setRulesModalOpen] = useState(false);

  const scriptLines = useMemo(() => splitScriptLines(scriptText), [scriptText]);
  const isAlignMode = scriptLines.length > 0;
  const transcribeRunning = stage === "uploading" || stage === "recognizing";
  const alignRunning = alignStage === "uploading" || alignStage === "recognizing" || alignStage === "aligning";
  const running = transcribeRunning || alignRunning;

  const { pickState, message, loadFileInfo, pickFile } = useFilePick(setSelectedFile, params.model);
  const fileIssue = fileRecognitionIssue(selectedFile, params.model);
  const dragActive = useFileDrop(loadFileInfo, active);
  const usesVolcengine = isVolcengineFileModel(params.model);
  const modelSupportsTimestamps = supportsAlignmentTimestamps(params.model);
  const usesSubtitlePipeline = isAlignMode || modelSupportsTimestamps;

  const activeAlignCues = alignEditorCues ? alignEditorCues[alignResultView] : null;
  const activeCues = isAlignMode ? activeAlignCues : editorCues;

  const textOutput = useMemo(() => {
    if (!result) return "";
    const opts = { smartFormat: subtitleFormat.smartFormat, customTerms: currentCustomTerms() };
    const raw = params.diarizationEnabled ? speakerText(result, opts) : plainText(result, opts);
    return subtitleFormat.localRulesEnabled ? applyLocalRulesToPlainText(raw, localRules) : raw;
  }, [result, params.diarizationEnabled, subtitleFormat.smartFormat, subtitleFormat.localRulesEnabled, localRules]);

  const handleImportScript = async () => {
    setScriptError("");
    try {
      await pickScriptFile();
    } catch (error) {
      setScriptError(String(error));
    }
  };

  const handlePasteScript = async () => {
    setScriptError("");
    try {
      const text = await navigator.clipboard.readText();
      if (!text.trim()) {
        setScriptError("剪贴板里没有可用文本");
        return;
      }
      setScriptText(text);
    } catch {
      setScriptError("无法读取剪贴板，请直接在输入框按 Ctrl+V 粘贴");
    }
  };

  const handleExport = async (format: ExportFormat) => {
    const cues = activeCues ?? [];
    if (usesSubtitlePipeline && cues.length === 0) return;
    if (!usesSubtitlePipeline && !textOutput && cues.length === 0) return;
    try {
      const path = await exportTranscriptionFile(format, cues, selectedFile, {
        suffix: isAlignMode ? (alignResultView === "optimized" ? ".对齐修正" : ".对齐") : undefined,
        plainOverride: !usesSubtitlePipeline && format === "txt" ? textOutput : undefined,
      });
      if (!path) return;
      notify("已导出");
    } catch (error) {
      notifyError(`导出失败：${String(error)}`);
    }
  };

  const updateActiveCues = (next: NonNullable<typeof activeCues>) => {
    if (isAlignMode && alignEditorCues) {
      setRuntime({ alignEditorCues: { ...alignEditorCues, [alignResultView]: next } });
    } else {
      setRuntime({ editorCues: next });
    }
  };

  const activeError = (isAlignMode ? alignErrorMessage : errorMessage) || fileIssue || message;
  const activeStatus = alignRunning ? (alignStatusText || "正在对齐文稿…") : (statusText || "正在转写…");
  const hasSubtitleResult = Boolean(activeCues && activeCues.length > 0);
  const hasTextResult = Boolean(textOutput);

  return (
    <>
      <SimpleSplit
        controls={
          <>
            <div
              role="button"
              tabIndex={0}
              onClick={() => !running && pickState !== "loading" && void pickFile()}
              onKeyDown={(event) => {
                if ((event.key === "Enter" || event.key === " ") && !running && pickState !== "loading") {
                  event.preventDefault();
                  void pickFile();
                }
              }}
              className={cn(
                "cursor-pointer rounded-[var(--radius-md)] border transition-colors focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                dragActive
                  ? "border-[var(--color-accent)] bg-[var(--accent-soft)]"
                  : selectedFile
                    ? "border-[var(--color-line-strong)] bg-[var(--color-surface)] hover:border-[var(--color-line-hover)]"
                    : "border-dashed border-[var(--color-line-strong)] bg-[var(--color-surface)]/70 hover:border-[var(--color-accent)] hover:bg-[var(--accent-soft)]",
                selectedFile ? "flex items-center justify-between gap-2.5 px-3.5 py-3" : "flex flex-col items-center gap-1.5 px-4 py-5 text-center",
              )}
            >
              {selectedFile ? (
                <>
                  <div className="flex min-w-0 items-center gap-2.5">
                    <FileAudio className="h-4 w-4 flex-none text-[var(--color-accent-text)]" strokeWidth={1.75} aria-hidden />
                    <div className="min-w-0">
                      <div className="truncate text-[13px] font-medium text-[var(--color-fg)]">{selectedFile.name}</div>
                      <div className="mt-0.5 text-[11.5px] tabular-nums text-[var(--color-fg-subtle)]">{formatSize(selectedFile.size)}</div>
                    </div>
                  </div>
                  <Button
                    size="sm"
                    disabled={running || pickState === "loading"}
                    onClick={(event) => {
                      event.stopPropagation();
                      void pickFile();
                    }}
                  >
                    更换
                  </Button>
                </>
              ) : (
                <>
                  <Upload className="h-4 w-4 text-[var(--color-fg-muted)]" strokeWidth={1.8} aria-hidden />
                  <div className="text-[13px] font-medium text-[var(--color-fg)]">选择或拖入音视频文件</div>
                  <div className="text-[11.5px] text-[var(--color-fg-subtle)]">MP3 · WAV · M4A · MP4</div>
                </>
              )}
            </div>

            <Group title="转写设置">
              <TranscriptionModelRow forSubtitles={isAlignMode} />
              <Row label="文稿对齐" hint="导入或粘贴原始文稿，按音频自动匹配每句起止时间并生成字幕。">
                <Button
                  size="sm"
                  variant={isAlignMode ? "ghost" : "text"}
                  disabled={running || (!modelSupportsTimestamps && !isAlignMode)}
                  title={!modelSupportsTimestamps && !isAlignMode ? "当前模型不支持时间戳" : undefined}
                  onClick={() => {
                    setScriptError("");
                    setScriptModalOpen(true);
                  }}
                >
                  <PencilLine className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                  <span>编辑</span>
                </Button>
                {isAlignMode && (
                  <button
                    type="button"
                    title="清空文稿"
                    aria-label="清空文稿"
                    disabled={running}
                    onClick={() => setScriptText("")}
                    className="inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-[var(--color-fg-subtle)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                  >
                    <X className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                  </button>
                )}
              </Row>
              <Row label="智能排版" hint="保持英文词组完整不拆分，自动补全中英文空格、规范常见词大小写，并清理字幕行尾弱标点。">
                <Switch
                  checked={subtitleFormat.smartFormat}
                  onChange={(smartFormat) => updateSubtitleFormat({ smartFormat })}
                  label="智能排版"
                />
              </Row>
              {!isAlignMode && (
                <Row label="本地规则" hint="与语音输入共用同一套本地规则，转写完成后自动清理语气词、口吃与自定义替换词，零费用且保留时间戳。">
                  <Button size="sm" variant="text" onClick={() => setRulesModalOpen(true)}>
                    管理
                  </Button>
                  <Switch
                    checked={subtitleFormat.localRulesEnabled}
                    onChange={(localRulesEnabled) => updateSubtitleFormat({ localRulesEnabled })}
                    label="本地规则"
                  />
                </Row>
              )}
              {!usesVolcengine && !isAlignMode && (
                <Row label="区分说话人" hint="自动区分不同发言人并在转写结果中按说话人分段标注，适合会议与访谈录音。">
                  <Switch
                    checked={params.diarizationEnabled}
                    onChange={(diarizationEnabled) => setParams({ diarizationEnabled })}
                    label="区分说话人"
                  />
                </Row>
              )}
            </Group>
          </>
        }
        footer={
          <>
            {activeError && (
              <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
                {activeError}
              </p>
            )}
            {!hasApiKey && (
              <Button size="sm" onClick={openProviderSettings}>
                去配置语音服务密钥
              </Button>
            )}
            {running ? (
              <Button
                variant="danger"
                className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                onClick={alignRunning ? cancelAlignment : cancelTranscription}
              >
                {alignRunning ? "取消对齐" : "取消转写"}
              </Button>
            ) : isAlignMode ? (
              <Button
                variant="primary"
                className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                disabled={!selectedFile || Boolean(fileIssue)}
                onClick={() => void startAlignment(selectedFile)}
              >
                开始对齐
              </Button>
            ) : (
              <Button
                variant="primary"
                className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium"
                disabled={!selectedFile || Boolean(fileIssue)}
                onClick={startTranscription}
              >
                开始转写
              </Button>
            )}
          </>
        }
        stageClassName="p-0 bg-[var(--color-bg)] items-stretch justify-stretch"
        stage={
          running ? (
            <div className="flex h-full w-full items-center justify-center px-8">
              <TimelineWeaveLoader label={activeStatus} />
            </div>
          ) : usesSubtitlePipeline && hasSubtitleResult ? (
            <SubtitleEditor
              variant="compact"
              frameless
              mediaPath={selectedFile?.path ?? null}
              cues={activeCues ?? []}
              onCuesChange={updateActiveCues}
              undoScopeKey={`${selectedFile?.path ?? ""}:${isAlignMode ? `align:${alignJobId}:${alignResultView}` : `transcribe:${jobId}`}`}
              onPausesDetected={setAudioPauses}
              headerLeft={
                isAlignMode && alignEditorCues ? (
                  <Tabs<AlignResultView>
                    variant="view"
                    ariaLabel="对齐结果视图"
                    tabs={[
                      { key: "script", label: "完全按文稿" },
                      { key: "optimized", label: "识别修正" },
                    ]}
                    active={alignResultView}
                    onChange={(value) => setRuntime({ alignResultView: value })}
                  />
                ) : undefined
              }
              headerRight={
                <>
                  {!isAlignMode && <LocalOptimizeButton />}
                  {!isAlignMode && <AiOptimizeButton />}
                  <ExportMenuButton onSelect={(format) => void handleExport(format)} />
                </>
              }
            />
          ) : !usesSubtitlePipeline && hasTextResult ? (
            <div className="flex h-full min-h-0 w-full flex-col">
              <div className="flex items-center justify-end gap-1.5 border-b border-[var(--color-line)] px-5 py-2.5">
                <ExportMenuButton
                  formats={["txt"]}
                  onSelect={(format) => void handleExport(format)}
                />
              </div>
              <div className="min-h-0 flex-1 overflow-y-auto px-7 py-6">
                <p className="select-text whitespace-pre-wrap break-words text-[13.5px] leading-7 text-[var(--color-fg)]">
                  {textOutput}
                </p>
              </div>
            </div>
          ) : (
            <div className="flex h-full w-full flex-col items-center justify-center gap-2.5 text-center">
              <FileAudio className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
              <p className="text-[13px] text-[var(--color-fg-subtle)]">转写结果将显示在这里</p>
            </div>
          )
        }
      />

      <Modal
        open={scriptModalOpen}
        onClose={() => setScriptModalOpen(false)}
        title="文稿对齐"
        padded={false}
        className="h-[68vh] max-h-[580px] max-w-[600px]"
        bodyClassName="flex flex-col overflow-hidden"
        footer={
          <>
            {scriptError && (
              <span role="alert" className="mr-auto min-w-0 truncate text-xs text-[var(--color-err)]">
                {scriptError}
              </span>
            )}
            <Button size="sm" variant="primary" onClick={() => setScriptModalOpen(false)}>
              完成
            </Button>
          </>
        }
      >
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--color-line)] px-5 py-2.5">
          <div className="flex items-center gap-1.5">
            <Button size="sm" onClick={() => void handleImportScript()}>
              <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>导入</span>
            </Button>
            <Button size="sm" onClick={() => void handlePasteScript()}>
              <ClipboardPaste className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>粘贴</span>
            </Button>
          </div>
          <Button
            size="sm"
            variant="dangerText"
            disabled={!scriptText}
            onClick={() => {
              setScriptText("");
              setScriptError("");
            }}
          >
            <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
            <span>清空</span>
          </Button>
        </div>

        <textarea
          aria-label="文稿对齐内容"
          value={scriptText}
          onChange={(event) => {
            setScriptText(event.target.value);
            if (scriptError) setScriptError("");
          }}
          placeholder="输入或粘贴文稿内容…"
          className="min-h-0 flex-1 w-full resize-none bg-transparent px-5 py-4 text-[13.5px] leading-7 text-[var(--color-fg)] placeholder:text-[var(--color-fg-faint)] outline-none"
        />
      </Modal>

      <LocalRulesModal open={rulesModalOpen} onClose={() => setRulesModalOpen(false)} />
    </>
  );
}

/** 4. 更多功能：与语音输入一致的「左 368px 顶部 3 切换配置 + 右动画演示舞台」（翻译输入 / 选区编辑 / 语音问答）。 */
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
