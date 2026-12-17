import { create } from "zustand";
import { t } from "@/i18n";
import { CMD, cmd } from "@/lib/tauri";
import {
  DEFAULT_REALTIME_ASR_MODEL,
  isSupportedRealtimeModel,
} from "@/features/asr/modelOptions";
import { defaultSubtitleFontFamily, isWindows } from "@/lib/platform";
import {
  DEFAULT_TRANSLATION_SOURCE_LANG,
  DEFAULT_TRANSLATION_TARGET_LANG,
} from "@/features/translation/languages";
import { EMPTY_SHORTCUT, type ShortcutCombo } from "@/features/dictation/hotkeys";

/**
 * 声音来源用一个字符串 id 表达："mic:default" / "system:default" 是最上面的
 * 默认麦克风/系统音频；"mic:<设备名>" / "system:<设备名>" 指向某个具体的输入/
 * 播放设备（系统音频这边是把播放设备当输入设备做 loopback 采集）。
 */
export type SubtitleSource = string;
export type SubtitleSourceKind = "mic" | "system";
export const DEFAULT_SUBTITLE_SOURCE: SubtitleSource = "mic:default";

export function buildSubtitleSource(kind: SubtitleSourceKind, deviceName?: string): SubtitleSource {
  return deviceName ? `${kind}:${deviceName}` : `${kind}:default`;
}

export function parseSubtitleSource(source: SubtitleSource): { kind: SubtitleSourceKind; deviceName?: string } {
  const [kind, ...rest] = source.split(":");
  const deviceName = rest.join(":");
  return {
    kind: kind === "system" ? "system" : "mic",
    deviceName: deviceName && deviceName !== "default" ? deviceName : undefined,
  };
}

export type SubtitleAnchor = "top" | "center" | "bottom";
export type SubtitleMode = "scroll" | "replace";
export type SubtitleAnimationEasing = "ease-out" | "ease-in-out" | "linear" | "ease-in";
/** 双语时的显示范围：bilingual = 原文+译文都显示；translationOnly = 只显示译文。 */
export type SubtitleTranslationLayout = "bilingual" | "translationOnly";
/** 双语时的上下顺序。 */
export type SubtitleTranslationOrder = "sourceFirst" | "translationFirst";
/** 实时字幕输出位置：desktop = 桌面悬浮窗，obs = OBS 浏览器源，spout2 = 仅输出到 OBS（Spout2 共享纹理，仅 Windows）。 */
export type SubtitleOutputMode = "desktop" | "obs" | "spout2";

export interface SubtitlePrefs {
  source: SubtitleSource;
  asrModel: string;
  mode: SubtitleMode;
  fontFamily: string;
  /** 字号，屏幕高度的百分比 */
  fontSizePercent: number;
  lineCount: number;
  /** 字幕框最大宽度，屏幕宽度的百分比 */
  widthPercent: number;
  anchor: SubtitleAnchor;
  /** 相对锚点的位置偏移，屏幕高度的百分比 */
  offsetYPercent: number;
  textColor: string;
  backgroundColor: string;
  backgroundOpacity: number;
  rounded: number;
  /** 位移动画：内容更新时的左右平移（单句替换）/上下滚动（滚动累积）。 */
  motionEnabled: boolean;
  motionDurationMs: number;
  motionEasing: SubtitleAnimationEasing;
  /** 淡入动画：新增文字出现时的不透明度过渡。 */
  fadeEnabled: boolean;
  fadeDurationMs: number;
  fadeEasing: SubtitleAnimationEasing;
  /** 是否翻译字幕；用哪个模型由共用的翻译设置（`useTranslationStore`）决定。 */
  translationEnabled: boolean;
  translationSourceLang: string;
  translationTargetLang: string;
  translationLayout: SubtitleTranslationLayout;
  translationOrder: SubtitleTranslationOrder;
  /** 输出到 OBS 浏览器源（旧版兼容字段，与 outputMode === "obs" 保持同步）。 */
  obsOutputEnabled: boolean;
  /** 实时字幕输出方式：桌面 / OBS 浏览器源 / OBS (Spout2)。 */
  outputMode: SubtitleOutputMode;
  /** 鼠标穿透：开启后鼠标点击直接穿过桌面字幕窗口，不遮挡下方窗口操作。 */
  clickThrough: boolean;
}

type Tone = "" | "ok" | "err";

interface SubtitleState {
  prefs: SubtitlePrefs;
  running: boolean;
  previewActive: boolean;
  statusText: string;
  statusTone: Tone;
  latestText: string;
  shortcut: ShortcutCombo;
  shortcutLabel: string;
  /** 字幕当前是否实际输出到 OBS（连接就绪且"输出到 OBS"开关打开），用于界面隐藏不适用的样式项。 */
  obsOutputActive: boolean;
  /** 当前或最近一次实时字幕会话记录的条数，用于控制导出入口。 */
  recordCount: number;
  patch: (partial: Partial<SubtitlePrefs>) => void;
  setRuntime: (
    partial: Partial<
      Pick<
        SubtitleState,
        "running" | "previewActive" | "statusText" | "statusTone" | "latestText" | "shortcut" | "shortcutLabel" | "obsOutputActive" | "recordCount"
      >
    >,
  ) => void;
}

const SUBTITLE_PREFS_KEY = "sayItSubtitlePrefs";

const defaults = (): SubtitlePrefs => ({
  source: DEFAULT_SUBTITLE_SOURCE,
  asrModel: DEFAULT_REALTIME_ASR_MODEL,
  mode: "replace",
  fontFamily: defaultSubtitleFontFamily,
  fontSizePercent: 2.6,
  lineCount: 1,
  widthPercent: 46,
  anchor: "bottom",
  offsetYPercent: 6,
  textColor: "#ffffff",
  backgroundColor: "#05070a",
  backgroundOpacity: 72,
  rounded: 18,
  motionEnabled: false,
  motionDurationMs: 120,
  motionEasing: "ease-out",
  fadeEnabled: false,
  fadeDurationMs: 180,
  fadeEasing: "ease-out",
  translationEnabled: false,
  translationSourceLang: DEFAULT_TRANSLATION_SOURCE_LANG,
  translationTargetLang: DEFAULT_TRANSLATION_TARGET_LANG,
  translationLayout: "bilingual",
  translationOrder: "translationFirst",
  obsOutputEnabled: false,
  outputMode: "desktop",
  clickThrough: false,
});

const SUBTITLE_ANIMATION_EASINGS: SubtitleAnimationEasing[] = ["ease-out", "ease-in-out", "linear", "ease-in"];

function clampEasing(value: unknown, fallback: SubtitleAnimationEasing): SubtitleAnimationEasing {
  return SUBTITLE_ANIMATION_EASINGS.includes(value as SubtitleAnimationEasing)
    ? (value as SubtitleAnimationEasing)
    : fallback;
}

// 旧版本只存 "microphone"/"system" 两个粗粒度值，迁移成新的 "kind:default" 格式，
// 避免下拉框因为找不到匹配项而显示成原始字符串。
function migrateLegacySource(source: string): string {
  if (source === "microphone") return buildSubtitleSource("mic");
  if (source === "system") return buildSubtitleSource("system");
  return source;
}

/**
 * 把任意输入夹到 [min, max]，只有**非有限数**才回退到 fallback。
 *
 * 原先统一写成 `Number(x) || fallback`，而 `0 || fallback` 取的是 fallback——
 * 于是下限为 0 或负数的档位永远设不上去：背景不透明度拖到 0 会弹回 72、
 * 圆角拖到 0 会弹回 18、位置偏移设到 0 会弹回 6，而且错误值还会被持久化。
 * 这三档恰好是 OBS / 录屏最常用的设置。null / undefined / 空串按缺省处理，
 * 因为 `Number(null) === 0` 会把「没存过」误读成用户选了 0。
 */
function clampNumber(value: unknown, min: number, max: number, fallback: number): number {
  const parsed = value === null || value === undefined || value === "" ? Number.NaN : Number(value);
  return Math.min(max, Math.max(min, Number.isFinite(parsed) ? parsed : fallback));
}

function resolveOutputMode(rawMode: unknown, obsOutputEnabled: unknown): SubtitleOutputMode {
  if (rawMode === "spout2") return isWindows ? "spout2" : "desktop";
  if (rawMode === "obs") return "obs";
  if (rawMode === "desktop") return "desktop";
  return obsOutputEnabled === true ? "obs" : "desktop";
}

function clampPrefs(prefs: SubtitlePrefs): SubtitlePrefs {
  // 旧版的 translationModel 可能还留在 localStorage 回退镜像里，不能随字幕设置写回后端。
  const { translationModel: _legacy, ...current } = prefs as SubtitlePrefs & { translationModel?: unknown };
  const outputMode = resolveOutputMode(prefs.outputMode, prefs.obsOutputEnabled);
  return {
    ...current,
    asrModel: isSupportedRealtimeModel(prefs.asrModel) ? prefs.asrModel : DEFAULT_REALTIME_ASR_MODEL,
    source: migrateLegacySource(prefs.source),
    fontSizePercent: clampNumber(prefs.fontSizePercent, 1.5, 6, 2.6),
    lineCount: Math.round(clampNumber(prefs.lineCount, 1, 4, 1)),
    widthPercent: clampNumber(prefs.widthPercent, 20, 70, 46),
    offsetYPercent: clampNumber(prefs.offsetYPercent, -17, 20, 6),
    backgroundOpacity: clampNumber(prefs.backgroundOpacity, 0, 100, 72),
    rounded: clampNumber(prefs.rounded, 0, 36, 18),
    motionEnabled: prefs.motionEnabled !== false,
    motionDurationMs: clampNumber(prefs.motionDurationMs, 60, 400, 120),
    motionEasing: clampEasing(prefs.motionEasing, "ease-out"),
    fadeEnabled: prefs.fadeEnabled !== false,
    fadeDurationMs: clampNumber(prefs.fadeDurationMs, 60, 500, 180),
    fadeEasing: clampEasing(prefs.fadeEasing, "ease-out"),
    translationEnabled: prefs.translationEnabled === true,
    translationSourceLang: prefs.translationSourceLang || DEFAULT_TRANSLATION_SOURCE_LANG,
    translationTargetLang: prefs.translationTargetLang || DEFAULT_TRANSLATION_TARGET_LANG,
    translationLayout: prefs.translationLayout === "translationOnly" ? "translationOnly" : "bilingual",
    translationOrder: prefs.translationOrder === "translationFirst" ? "translationFirst" : "sourceFirst",
    obsOutputEnabled: outputMode === "obs",
    outputMode,
    clickThrough: prefs.clickThrough === true,
  };
}

function readStored(): SubtitlePrefs {
  const base = defaults();
  try {
    const raw = localStorage.getItem(SUBTITLE_PREFS_KEY);
    if (raw) Object.assign(base, JSON.parse(raw));
  } catch {
    /* noop */
  }
  return clampPrefs(base);
}

function persist(prefs: SubtitlePrefs) {
  try {
    localStorage.setItem(SUBTITLE_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    /* noop */
  }
}

let subtitleSaveInFlight = false;
let subtitleSaveQueued = false;
let subtitleRoutingSyncQueued = false;

async function flushSubtitleSettings(get: () => SubtitleState) {
  if (subtitleSaveInFlight) {
    subtitleSaveQueued = true;
    return;
  }
  subtitleSaveInFlight = true;
  try {
    do {
      subtitleSaveQueued = false;
      const syncRouting = subtitleRoutingSyncQueued;
      subtitleRoutingSyncQueued = false;
      const latest = get().prefs;
      await cmd(CMD.updateAppSettings, { domain: "subtitles", value: latest }).catch(() => undefined);
      if (syncRouting) {
        await cmd(CMD.applySubtitleObsRouting).catch(() => undefined);
      } else if (get().running || latest.outputMode === "spout2") {
        await cmd(CMD.syncSubtitlePresentation).catch(() => undefined);
      }
    } while (subtitleSaveQueued);
  } finally {
    subtitleSaveInFlight = false;
  }
}

export const useSubtitleStore = create<SubtitleState>((set, get) => ({
  prefs: readStored(),
  running: false,
  previewActive: false,
  statusText: t("common.subtitles.idleStatus"),
  statusTone: "",
  latestText: "",
  shortcut: { ...EMPTY_SHORTCUT },
  shortcutLabel: "",
  obsOutputActive: false,
  recordCount: 0,
  patch: (partial) => {
    const normalizedPartial: Partial<SubtitlePrefs> = { ...partial };
    if ("outputMode" in partial && partial.outputMode) {
      normalizedPartial.obsOutputEnabled = partial.outputMode === "obs";
      subtitleRoutingSyncQueued = true;
    } else if ("obsOutputEnabled" in partial && !("outputMode" in partial)) {
      normalizedPartial.outputMode = partial.obsOutputEnabled ? "obs" : "desktop";
      subtitleRoutingSyncQueued = true;
    }
    const next = clampPrefs({ ...get().prefs, ...normalizedPartial });
    persist(next);
    set({ prefs: next });
    void flushSubtitleSettings(get);
  },
  setRuntime: (partial) => set(partial),
}));

export function hydrateSubtitlePrefs(value: Record<string, unknown>) {
  // 后端配置若只含旧版 obsOutputEnabled 而缺省 outputMode，不能被本地镜像的 outputMode 覆盖。
  const merged: Record<string, unknown> = { ...readStored(), ...value };
  if (!("outputMode" in value) && "obsOutputEnabled" in value) {
    delete merged.outputMode;
  }
  const next = clampPrefs(merged as unknown as SubtitlePrefs);
  persist(next);
  useSubtitleStore.setState({ prefs: next });
}

/** 字幕条右上角按钮在主窗口外改写配置时同步到前端，不再回写后端。 */
export function applyExternalSubtitlePrefs(partial: Partial<SubtitlePrefs>) {
  const next = clampPrefs({ ...useSubtitleStore.getState().prefs, ...partial });
  persist(next);
  useSubtitleStore.setState({ prefs: next });
}
