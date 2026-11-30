import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { CircleAlert, Copy, Download, FileAudio, Mic, Monitor, Sparkles, Upload } from "lucide-react";
import { FeatureDemo, type FeatureDemoKind } from "@/components/FeatureDemo";
import { Button } from "@/components/ui/Button";
import { ColorInput } from "@/components/ui/ColorInput";
import { Group, Row, ROW_CONTROL_W, SliderRow, SubRows } from "@/components/ui/Group";
import { FloatingOrbIcon } from "@/components/ui/icons";
import { Input, Select } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/clipboard";
import { CMD, cmd } from "@/lib/tauri";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  FLOATING_ORB_OPACITY_RANGE,
  FLOATING_ORB_SIZE_PERCENT_RANGE,
} from "@/floating-orb/interaction";
import { isVolcengineFileModel, useModelCatalogRevision } from "@/features/asr/modelRegistry";
import { useAsrUsageIssue } from "@/features/models/usage";
import { hideSubtitlePreview, showSubtitlePreview, toggleSubtitles } from "@/features/subtitles/controller";
import {
  cancelTranscription,
  openProviderSettings,
  startTranscription,
} from "@/features/transcription/controller";
import {
  defaultSrtName,
  fileRecognitionIssue,
  formatSize,
  useFileDrop,
  useFilePick,
} from "@/features/transcription/filePicker";
import { editablePlainText, plainText, speakerText } from "@/features/transcription/subtitles";
import { TranslationModelRow } from "@/features/translation/TranslationModelRow";
import { useTranslationLanguageOptions } from "@/features/translation/languages";
import { useCachedQuery } from "@/hooks/useCachedQuery";
import { POLISH_SCENE_GROUPS, useDictPrefs, type PolishLevel } from "@/store/useDictPrefs";
import { useDictationStore } from "@/store/useDictationStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { useMouseGestureStore } from "@/store/useMouseGestureStore";
import { useSubtitleStore, type SubtitleAnchor } from "@/store/useSubtitleStore";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";
import { AsrModelRow, MicRow, ShortcutRows } from "@/views/dictation/DictationSections";
import { EnvironmentStatus, setupStatusQuery } from "@/views/SettingsSetupPanel";
import { SmartLlmRow } from "@/views/smart-text/ModelRows";
import { SubtitleAsrRow, SubtitleModeRow, SubtitleSourceRow } from "@/views/subtitles/SubtitleSections";
import { useSubtitlePreviewLifecycle } from "@/views/subtitles/SubtitlesPage";
import { TranscriptionModelRow, useTranscriptionSettings } from "@/views/TranscriptionView";

export { SimpleSettings } from "./SimpleSettings";

type SimpleDictFeature = "dictate" | "polish" | "orb";
type SimpleTransOutput = "text" | "subtitles";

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

const SUBTITLE_SWATCHES = [
  { id: "obsidian", label: "纯黑高对比", bg: "#05070a", fg: "#ffffff" },
  { id: "slate", label: "深蓝灰", bg: "#0f172a", fg: "#f8fafc" },
  { id: "light", label: "浅色底", bg: "#ffffff", fg: "#0f172a" },
  { id: "cinema", label: "黑底黄字", bg: "#05070a", fg: "#fde047" },
] as const;

/** 与原生字幕预览（src-tauri/src/application/subtitles/preview.rs）完全一致的示例句库。 */
const NATIVE_PREVIEW_SCRIPT: ReadonlyArray<readonly [string, string]> = [
  ["嗨，很高兴认识你，这是实时字幕的预览效果。", "Hi, nice to meet you — this is a preview of the live captions."],
  ["你可以在这里调整字体、颜色、位置和动画，所见即所得。", "You can adjust the font, color, position and animation here, and see the result instantly."],
  ["开启字幕翻译后，识别到的内容会实时翻译成你选择的语言。", "Once translation is turned on, recognized speech is translated into your chosen language in real time."],
  ["调整满意后，点击开始字幕就可以正式使用啦。", "Once you're happy with the look, just click Start Captions to begin using it."],
];

function previewSentenceDuration(index: number, translationEnabled: boolean) {
  const [source, translation] = NATIVE_PREVIEW_SCRIPT[index];
  const sourceMs = Array.from(source).length * 60;
  const translationMs = translationEnabled ? Array.from(translation).length * 26 + 260 : 0;
  return Math.max(sourceMs, translationMs) + (index === NATIVE_PREVIEW_SCRIPT.length - 1 ? 3000 : 900);
}

/** 与 src-tauri/src/application/subtitles/preview.rs::frame_at 同源的逐字流式帧计算。 */
function previewFrameAt(
  elapsedMs: number,
  mode: "replace" | "scroll",
  lineCount: number,
  translationEnabled: boolean,
  translationLayout: "bilingual" | "translationOnly",
): [string, string] {
  const durations = NATIVE_PREVIEW_SCRIPT.map((_, i) => previewSentenceDuration(i, translationEnabled));
  const cycle = durations.reduce((sum, item) => sum + item, 0);
  let ms = cycle > 0 ? Math.floor(elapsedMs) % cycle : 0;
  let index = 0;
  while (index < durations.length - 1 && ms >= durations[index]) {
    ms -= durations[index];
    index += 1;
  }

  const buildTrack = (isTranslation: boolean) => {
    const text = isTranslation ? NATIVE_PREVIEW_SCRIPT[index][1] : NATIVE_PREVIEW_SCRIPT[index][0];
    const count = isTranslation ? Math.floor(Math.max(0, ms - 260) / 26) + 1 : Math.floor(ms / 60) + 1;
    const current = Array.from(text).slice(0, count).join("");
    if (mode === "replace") return current;
    const start = Math.max(0, index + 1 - Math.max(1, lineCount));
    const history = NATIVE_PREVIEW_SCRIPT
      .slice(start, index)
      .map((pair) => (isTranslation ? pair[1] : pair[0]));
    return [...history, current].join("\n");
  };

  if (!translationEnabled) return [buildTrack(false), ""];
  if (translationLayout === "translationOnly") return [buildTrack(true), ""];
  return [buildTrack(false), buildTrack(true)];
}

const SIMPLE_LEFT_PANE_STYLE = { "--row-control-w": "11.75rem" } as CSSProperties;

function hexToRgba(hex: string, opacityPercent: number) {
  const clean = hex.replace("#", "").trim();
  const full = clean.length === 3 ? clean.split("").map((c) => c + c).join("") : clean;
  if (!/^[0-9a-fA-F]{6}$/.test(full)) return `rgba(12, 12, 14, ${opacityPercent / 100})`;
  const r = parseInt(full.slice(0, 2), 16);
  const g = parseInt(full.slice(2, 4), 16);
  const b = parseInt(full.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(100, opacityPercent)) / 100})`;
}

function formatCueTime(ms: number) {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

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
        <div className="flex min-h-0 flex-1 flex-col justify-start gap-[22px] px-[22px] pt-5 pb-4 md:overflow-y-auto">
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
      <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title="环境状态" className="max-w-xl" bodyClassName="py-1">
        <EnvironmentStatus />
      </Modal>
    </>
  );
}

/** 1. 语音输入：左 368px 顶对齐配置 + 底就绪状态 | 右纯净单一动画 + 底部试说输入框。 */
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
                  onClick={() => setFeature(item.key)}
                  className={cn(
                    "inline-flex h-full cursor-pointer items-center justify-center gap-1.5 rounded-[5px] border px-2 text-[12px] transition-colors duration-[var(--dur-fast)]",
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
                <SubRows>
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
              )}
            </Group>
          )}
        </>
      }
      footer={<SimpleReadinessFoot />}
      stage={
        <div className="flex h-full w-full max-w-[520px] flex-col justify-between">
          <div className="flex flex-1 items-center justify-center py-4">
            <div className="w-full max-w-[440px]">
              <FeatureDemo
                key={demoKind}
                kind={demoKind}
                keyLabel={shortcutLabel || undefined}
                hold={pressHoldMode}
              />
            </div>
          </div>
          <Input
            aria-label="现场试说"
            value={tryText}
            onChange={(event) => setTryText(event.target.value)}
            placeholder={tryPlaceholder}
            className="h-10 rounded-[7px] px-3.5 shadow-[var(--shadow-sm)]"
          />
        </div>
      }
    />
  );
}

/** 2. 实时字幕：左 368px 顶对齐配置 + 底固定主按钮 | 右 16:9 1:1 真实 1080p 缩放预览 + 底部真实预览切换。 */
export function SimpleSubtitles() {
  useSubtitlePreviewLifecycle();
  const { prefs, running, previewActive, shortcutLabel, patch } = useSubtitleStore();
  const { targetOptions } = useTranslationLanguageOptions(prefs.translationSourceLang, prefs.translationTargetLang);
  const stageRef = useRef<HTMLDivElement>(null);
  const [stageWidth, setStageWidth] = useState(640);
  const [previewElapsedMs, setPreviewElapsedMs] = useState(0);

  const realPreviewActive = previewActive || running;

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const sync = () => {
      const next = el.clientWidth;
      if (next > 0) setStageWidth(next);
    };
    sync();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(sync);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (realPreviewActive) return;
    const started = performance.now();
    setPreviewElapsedMs(0);
    const timer = window.setInterval(() => {
      setPreviewElapsedMs(performance.now() - started);
    }, 50);
    return () => window.clearInterval(timer);
  }, [realPreviewActive]);

  const [streamMain, streamTranslation] = previewFrameAt(
    previewElapsedMs,
    prefs.mode,
    prefs.lineCount,
    prefs.translationEnabled,
    prefs.translationLayout,
  );
  const translationFirst = prefs.translationEnabled && prefs.translationOrder === "translationFirst";

  // 以真实 1920×1080 逻辑像素按原生 subtitles/mod.rs + overlay-core/src/subtitle/model.rs 逐像素计算，
  // 再用 transform: scale(stageWidth / 1920) 整体等比缩小，避免 WebView 最小 12px 字号限制导致失真。
  const scale = stageWidth / 1920;
  const fontSize = Math.round((1080 * prefs.fontSizePercent) / 100);
  const lineHeight = Math.round(fontSize * 1.38);
  const blockWidth = Math.round((1920 * prefs.widthPercent) / 100);
  const offsetY = Math.round((1080 * prefs.offsetYPercent) / 100);
  const visibleLines = prefs.mode === "replace" ? 1 : Math.max(1, prefs.lineCount);
  const flowHeight = lineHeight * visibleLines;

  const mainBlock = streamMain ? { key: "source", text: streamMain, translation: false } : null;
  const translationBlock = streamTranslation ? { key: "translation", text: streamTranslation, translation: true } : null;
  const orderedBlocks = (translationFirst ? [translationBlock, mainBlock] : [mainBlock, translationBlock])
    .filter((block): block is NonNullable<typeof block> => block !== null);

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
            <Row label="双语翻译">
              <Switch
                checked={prefs.translationEnabled}
                onChange={(translationEnabled) => patch({ translationEnabled })}
                label="双语翻译"
              />
            </Row>
            {prefs.translationEnabled && (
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
            )}
          </Group>

          <Group title="样式">
            <SubtitleModeRow />
            {prefs.mode === "scroll" && (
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
            )}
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
        <div className="flex w-full max-w-[640px] flex-col items-center gap-3.5">
          <div
            ref={stageRef}
            className="relative aspect-video w-full overflow-hidden rounded-[var(--radius-lg)] shadow-[var(--shadow-stage)]"
          >
            {running && (
              <span className="absolute top-3 left-3.5 z-20 inline-flex items-center gap-1.5 rounded-full bg-black/60 px-2.5 py-0.5 text-[11px] font-medium text-white backdrop-blur-md">
                <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--color-rec)]" aria-hidden />
                字幕运行中
              </span>
            )}

            {/* 实景背景：16:9 等比裁切铺满，不拉伸 */}
            <img
              src="/subtitle-preview-backdrop.webp"
              alt=""
              draggable={false}
              className="pointer-events-none absolute inset-0 h-full w-full select-none object-cover object-center"
            />

            {realPreviewActive ? (
              <div className="relative z-10 flex h-full w-full items-center justify-center bg-black/32 px-6 backdrop-blur-[2px]">
                <div
                  role="status"
                  className="flex max-w-[340px] flex-col items-center gap-2 rounded-[var(--radius-md)] border border-white/15 bg-black/68 px-5 py-4 text-center text-white backdrop-blur-md"
                >
                  <Monitor className="h-5 w-5 text-white/85" strokeWidth={1.7} aria-hidden />
                  <p className="text-[13.5px] font-medium">
                    {running ? "实时字幕已在桌面窗口运行" : "真实字幕窗口已在桌面打开"}
                  </p>
                  <p className="text-xs leading-relaxed text-white/75">
                    请直接查看你的桌面窗口，左侧调整样式会实时同步；桌面字幕窗支持直接拖动定位。
                  </p>
                </div>
              </div>
            ) : (
              <div
                aria-label="字幕效果预览"
                className="pointer-events-none absolute top-0 left-0 z-10 flex flex-col items-center"
                style={{
                  width: 1920,
                  height: 1080,
                  transform: `scale(${scale})`,
                  transformOrigin: "top left",
                  justifyContent:
                    prefs.anchor === "top"
                      ? "flex-start"
                      : prefs.anchor === "center"
                        ? "center"
                        : "flex-end",
                }}
              >
                <div
                  className="flex flex-col"
                  style={{
                    width: blockWidth,
                    gap: 10,
                    marginTop: prefs.anchor === "top" ? offsetY : undefined,
                    marginBottom: prefs.anchor === "bottom" ? offsetY : undefined,
                    transform: prefs.anchor === "center" ? `translateY(${offsetY}px)` : undefined,
                  }}
                >
                  {orderedBlocks.map((block) => {
                    const alphaScale = block.translation ? 0.92 : 1;
                    const padY = block.translation ? 10 : 14;
                    const isReplace = prefs.mode === "replace";
                    return (
                      <div
                        key={block.key}
                        className="overflow-hidden"
                        style={{
                          width: blockWidth,
                          height: flowHeight + padY * 2 + 2,
                          padding: `${padY}px 22px`,
                          borderRadius: prefs.rounded,
                          backgroundColor: hexToRgba(prefs.backgroundColor, prefs.backgroundOpacity * alphaScale),
                          color: block.translation ? hexToRgba(prefs.textColor, 92) : prefs.textColor,
                          fontSize,
                          lineHeight: `${lineHeight}px`,
                          fontFamily: prefs.fontFamily || undefined,
                          border: `1px solid rgba(255, 255, 255, ${block.translation ? 0.092 : 0.08})`,
                        }}
                      >
                        <div
                          className={cn(
                            "flex w-full overflow-hidden",
                            isReplace ? "items-center justify-end" : "items-end",
                          )}
                          style={{ height: flowHeight }}
                        >
                          <span
                            className={cn(
                              "text-left",
                              isReplace ? "min-w-full whitespace-nowrap" : "w-full whitespace-pre-wrap break-words",
                            )}
                          >
                            {block.text}
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}
          </div>

          <div
            role="group"
            aria-label="字幕预览方式"
            className="inline-flex h-[30px] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
          >
            <button
              type="button"
              aria-pressed={!realPreviewActive}
              disabled={running}
              onClick={switchToQuick}
              className={cn(
                "inline-flex h-full cursor-pointer items-center rounded-[5px] border px-3 text-xs transition-colors duration-[var(--dur-fast)] disabled:cursor-not-allowed disabled:opacity-45",
                !realPreviewActive
                  ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                  : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
              )}
            >
              快速预览
            </button>
            <button
              type="button"
              aria-pressed={realPreviewActive}
              onClick={switchToReal}
              className={cn(
                "inline-flex h-full cursor-pointer items-center gap-1.5 rounded-[5px] border px-3 text-xs transition-colors duration-[var(--dur-fast)]",
                realPreviewActive
                  ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                  : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
              )}
            >
              真实预览
            </button>
          </div>
        </div>
      }
    />
  );
}

/** 3. 录音转写：左 368px 顶对齐文件与参数 + 底固定主按钮 | 右无废话文档舞台。 */
export function SimpleTranscription() {
  useModelCatalogRevision();
  const { hasApiKey } = useTranscriptionSettings();
  const {
    params,
    selectedFile,
    stage,
    statusText,
    errorMessage,
    result,
    editorCues,
    saveMessage,
    setParams,
    setSelectedFile,
    setRuntime,
  } = useTranscriptionStore();
  const [output, setOutput] = useState<SimpleTransOutput>("text");
  const [copied, setCopied] = useState(false);

  const running = stage === "uploading" || stage === "recognizing";
  const { pickState, message, loadFileInfo, pickFile } = useFilePick(setSelectedFile, params.model);
  const fileIssue = fileRecognitionIssue(selectedFile, params.model);
  const dragActive = useFileDrop(loadFileInfo);
  const usesVolcengine = isVolcengineFileModel(params.model);

  const textOutput = useMemo(() => {
    if (!result) return "";
    return params.diarizationEnabled ? speakerText(result) : plainText(result);
  }, [result, params.diarizationEnabled]);

  const copyResult = async () => {
    const content = output === "subtitles" ? editablePlainText(editorCues ?? []) : textOutput;
    if (!content) return;
    await copyText(content);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  const exportSrt = async () => {
    if (!editorCues || editorCues.length === 0) return;
    try {
      const path = await save({
        defaultPath: defaultSrtName(selectedFile),
        filters: [{ name: "SRT 字幕", extensions: ["srt"] }],
      });
      if (!path) return;
      await cmd(CMD.saveSubtitleSrt, { path, cues: editorCues });
      setRuntime({ saveMessage: `已导出：${path}` });
    } catch (error) {
      setRuntime({ saveMessage: `导出失败：${String(error)}` });
    }
  };

  const hasResult = output === "subtitles" ? Boolean(editorCues && editorCues.length > 0) : Boolean(textOutput);

  return (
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
                <div className="min-w-0">
                  <div className="truncate text-[13px] font-medium text-[var(--color-fg)]">{selectedFile.name}</div>
                  <div className="mt-0.5 text-[11.5px] text-[var(--color-fg-subtle)]">{formatSize(selectedFile.size)}</div>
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
            <Row label="输出格式">
              <Tabs<SimpleTransOutput>
                variant="view"
                ariaLabel="输出格式"
                tabs={[
                  { key: "text", label: "纯文本" },
                  { key: "subtitles", label: "字幕 SRT" },
                ]}
                active={output}
                onChange={setOutput}
              />
            </Row>
            <TranscriptionModelRow forSubtitles={output === "subtitles"} />
            {!usesVolcengine && (
              <Row label="区分说话人">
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
          {(errorMessage || fileIssue || message) && (
            <p role="alert" className="text-xs leading-relaxed text-[var(--color-err)]">
              {errorMessage || fileIssue || message}
            </p>
          )}
          {!hasApiKey && (
            <Button size="sm" onClick={openProviderSettings}>
              去配置语音服务密钥
            </Button>
          )}
          {running ? (
            <Button variant="danger" className="h-[38px] w-full rounded-[7px] text-[13.5px] font-medium" onClick={cancelTranscription}>
              取消转写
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
      stageClassName="p-6"
      stage={
        <div className="relative flex h-full w-full flex-col">
          {hasResult && (
            <div className="absolute top-3 right-3 z-10 flex items-center gap-1.5">
              {saveMessage && (
                <span className="max-w-[180px] truncate rounded-[var(--radius-xs)] bg-[var(--color-surface)]/90 px-2 py-1 text-[11.5px] text-[var(--color-fg-subtle)] backdrop-blur-sm">
                  {saveMessage}
                </span>
              )}
              <Button size="sm" onClick={() => void copyResult()}>
                <Copy className="h-3.5 w-3.5" aria-hidden />
                {copied ? "已复制" : "复制"}
              </Button>
              {output === "subtitles" && (
                <Button size="sm" onClick={() => void exportSrt()}>
                  <Download className="h-3.5 w-3.5" aria-hidden />
                  导出 .srt
                </Button>
              )}
            </div>
          )}

          <div className="min-h-0 flex-1 overflow-y-auto rounded-[var(--radius-md)] border border-[var(--color-line)] bg-[var(--color-surface)] px-6 py-6 shadow-[var(--shadow-sm)]">
            {!hasResult ? (
              <div className="flex h-full min-h-[280px] flex-col items-center justify-center gap-2 text-center">
                <FileAudio className="h-6 w-6 text-[var(--color-fg-faint)]" strokeWidth={1.6} aria-hidden />
                <p className="text-[13px] text-[var(--color-fg-subtle)]">
                  {running ? (statusText || "正在转写…") : "转写结果将显示在这里"}
                </p>
              </div>
            ) : output === "subtitles" ? (
              <div className="flex flex-col gap-3.5 pt-6">
                {(editorCues ?? []).map((cue) => (
                  <div key={cue.id} className="flex items-start gap-3 text-[13px] leading-relaxed">
                    <span className="mt-0.5 flex-none rounded-[var(--radius-xs)] bg-[var(--accent-soft)] px-1.5 py-0.5 font-mono text-[11px] tabular-nums text-[var(--color-accent-text)]">
                      {formatCueTime(cue.beginMs)}
                    </span>
                    <span className="min-w-0 flex-1 text-[var(--color-fg)]">
                      {cue.speakerId && (
                        <span className="mr-1.5 text-xs font-medium text-[var(--color-fg-subtle)]">说话人 {cue.speakerId}</span>
                      )}
                      {cue.text}
                    </span>
                  </div>
                ))}
              </div>
            ) : (
              <p className="select-text whitespace-pre-wrap break-words pt-6 text-[13.5px] leading-7 text-[var(--color-fg)]">
                {textOutput}
              </p>
            )}
          </div>
        </div>
      }
    />
  );
}
