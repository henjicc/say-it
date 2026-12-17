import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Monitor } from "lucide-react";
import { useI18n, type Locale } from "@/i18n";
import { CrossSlide } from "@/components/ui/CrossSlide";
import { cn } from "@/lib/cn";
import { subtitleFontStack } from "@/lib/platform";
import {
  applySubtitleFilterPreview,
  buildSubtitleFilterPreviewOptions,
  useSubtitleFilterStore,
} from "@/store/useSubtitleFilterStore";
import { runLocalRules } from "@/features/dictation/localRules";
import type { SubtitlePrefs } from "@/store/useSubtitleStore";
import {
  SUBTITLE_BACKDROP_SRC,
  fallbackMonitorLogicalSize,
  getCachedMonitorSize,
  queryMonitorLogicalSize,
  type MonitorLogicalSize,
} from "@/features/subtitles/previewAssets";

export { prefetchSubtitlePreviewAssets } from "@/features/subtitles/previewAssets";

/** 与原生字幕预览（src-tauri/src/application/subtitles/preview.rs）完全一致的示例句库。 */
const NATIVE_PREVIEW_SCRIPT: ReadonlyArray<readonly [string, string, string]> = [
  [
    "嗨，很高兴认识你，这是实时字幕的预览效果。",
    "嗨，很高興認識你，這是即時字幕的預覽效果。",
    "Hi, nice to meet you — this is a preview of the live captions.",
  ],
  [
    "你可以在这里调整字体、颜色、位置和动画，所见即所得。",
    "你可以在這裡調整字型、顏色、位置與動畫，所見即所得。",
    "You can adjust the font, color, position and animation here, and see the result instantly.",
  ],
  [
    "开启字幕翻译后，识别到的内容会实时翻译成你选择的语言。",
    "開啟字幕翻譯後，辨識到的內容會即時翻譯成你選擇的語言。",
    "Once translation is turned on, recognized speech is translated into your chosen language in real time.",
  ],
  [
    "调整满意后，点击开始字幕就可以正式使用啦。",
    "調整滿意後，點擊開始字幕就可以正式使用囉。",
    "Once you're happy with the look, just click Start Captions to begin using it.",
  ],
];

const FRESH_FADE_MAX = 10;
const OVERLAP_SEARCH_MAX = 200;
const SCROLL_SHRINK_HOLD_MS = 600;

/** 读取主窗口所在显示器的真实逻辑尺寸（已按系统缩放与屏幕比例换算），与 Rust 端 subtitles/mod.rs 同源。 */
function useActualMonitorSize(): MonitorLogicalSize {
  const [size, setSize] = useState<MonitorLogicalSize>(() => getCachedMonitorSize() ?? fallbackMonitorLogicalSize());

  useEffect(() => {
    let active = true;
    const sync = async () => {
      const next = await queryMonitorLogicalSize();
      if (!active || !next) return;
      setSize((prev) => (prev.width === next.width && prev.height === next.height ? prev : next));
    };

    void sync();
    let unlistenMove: (() => void) | undefined;
    let unlistenResize: (() => void) | undefined;
    try {
      const win = getCurrentWindow();
      void win.onMoved(() => void sync()).then((fn) => {
        if (!active) fn();
        else unlistenMove = fn;
      });
      void win.onResized(() => void sync()).then((fn) => {
        if (!active) fn();
        else unlistenResize = fn;
      });
    } catch {
      /* noop */
    }
    return () => {
      active = false;
      unlistenMove?.();
      unlistenResize?.();
    };
  }, []);

  return size;
}

function hexToRgba(hex: string, opacityPercent: number) {
  const clean = hex.replace("#", "").trim();
  const full = clean.length === 3 ? clean.split("").map((c) => c + c).join("") : clean;
  if (!/^[0-9a-fA-F]{6}$/.test(full)) return `rgba(5, 7, 10, ${opacityPercent / 100})`;
  const r = parseInt(full.slice(0, 2), 16);
  const g = parseInt(full.slice(2, 4), 16);
  const b = parseInt(full.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(100, opacityPercent)) / 100})`;
}

function pickPreviewLine(pair: readonly [string, string, string], locale: Locale, isTranslation: boolean): string {
  const [zhHans, zhHant, en] = pair;
  const zh = locale === "zh-Hant" ? zhHant : zhHans;
  const isEnPrimary = locale === "en";
  return isTranslation ? (isEnPrimary ? zh : en) : (isEnPrimary ? en : zh);
}

function previewSentenceDuration(index: number, translationEnabled: boolean, locale: Locale) {
  const pair = NATIVE_PREVIEW_SCRIPT[index];
  const isEnPrimary = locale === "en";
  const source = pickPreviewLine(pair, locale, false);
  const translation = pickPreviewLine(pair, locale, true);
  const sourceCharMs = isEnPrimary ? 26 : 60;
  const translationCharMs = isEnPrimary ? 60 : 26;
  const sourceMs = Array.from(source).length * sourceCharMs;
  const translationMs = translationEnabled ? Array.from(translation).length * translationCharMs + 260 : 0;
  return Math.max(sourceMs, translationMs) + (index === NATIVE_PREVIEW_SCRIPT.length - 1 ? 3000 : 900);
}

/** 与 src-tauri/src/application/subtitles/preview.rs::frame_at 完全同源的逐字流式帧计算。 */
function previewFrameAt(
  elapsedMs: number,
  mode: "replace" | "scroll",
  lineCount: number,
  translationEnabled: boolean,
  translationLayout: "bilingual" | "translationOnly",
  locale: Locale,
): [string, string] {
  const isEnPrimary = locale === "en";
  const pickPair = (pair: readonly [string, string, string], isTranslation: boolean) =>
    pickPreviewLine(pair, locale, isTranslation);
  const durations = NATIVE_PREVIEW_SCRIPT.map((_, i) => previewSentenceDuration(i, translationEnabled, locale));
  const cycle = durations.reduce((sum, item) => sum + item, 0);
  let ms = cycle > 0 ? Math.floor(elapsedMs) % cycle : 0;
  let index = 0;
  while (index < durations.length - 1 && ms >= durations[index]) {
    ms -= durations[index];
    index += 1;
  }

  const buildTrack = (isTranslation: boolean) => {
    const text = pickPair(NATIVE_PREVIEW_SCRIPT[index], isTranslation);
    const charMs = isTranslation ? (isEnPrimary ? 60 : 26) : (isEnPrimary ? 26 : 60);
    const count = isTranslation ? Math.floor(Math.max(0, ms - 260) / charMs) + 1 : Math.floor(ms / charMs) + 1;
    const current = Array.from(text).slice(0, count).join("");
    if (mode === "replace") return current;
    const start = Math.max(0, index + 1 - Math.max(1, lineCount));
    const history = NATIVE_PREVIEW_SCRIPT
      .slice(start, index)
      .map((pair) => pickPair(pair, isTranslation));
    return [...history, current].join("\n");
  };

  if (!translationEnabled) return [buildTrack(false), ""];
  if (translationLayout === "translationOnly") return [buildTrack(true), ""];
  return [buildTrack(false), buildTrack(true)];
}

/**
 * 1:1 复刻 IndicatorApp.tsx::useTextTrack + indicator.css 的单条字幕轨道：
 * 稳定前缀 + 新增字淡入（≤10 字符）+ 单句居中/超宽左移 或 滚动向上平滑位移。
 */
function PreviewTrackBlock({
  text,
  translation,
  prefs,
  blockWidth,
  flowHeight,
  fontSize,
  lineHeight,
  layoutKey,
}: {
  text: string;
  translation: boolean;
  prefs: SubtitlePrefs;
  blockWidth: number;
  flowHeight: number;
  fontSize: number;
  lineHeight: number;
  layoutKey: string;
}) {
  const flowRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const displayedRef = useRef("");
  const seenRef = useRef("");
  const lastTransformRef = useRef("");
  const scrollOffsetRef = useRef(0);
  const shrinkTimerRef = useRef(0);
  const shrinkTargetRef = useRef(0);
  const isReplace = prefs.mode === "replace";

  const clearShrink = () => {
    window.clearTimeout(shrinkTimerRef.current);
    shrinkTimerRef.current = 0;
  };

  const applyTransform = (skipAnimation: boolean, allowShrink = false) => {
    const content = contentRef.current;
    const flow = flowRef.current;
    if (!content || !flow) return;
    let next: string;
    if (isReplace) {
      const overflow = content.scrollWidth - flow.clientWidth;
      const offset = overflow > 0 ? -overflow : (flow.clientWidth - content.scrollWidth) / 2;
      next = `translate3d(${offset}px, 0, 0)`;
    } else {
      const overflow = content.scrollHeight - flow.clientHeight;
      let offset = overflow > 0 ? overflow : 0;
      if (offset < scrollOffsetRef.current && !skipAnimation && !allowShrink) {
        if (!shrinkTimerRef.current || shrinkTargetRef.current !== offset) {
          clearShrink();
          shrinkTargetRef.current = offset;
          shrinkTimerRef.current = window.setTimeout(() => {
            shrinkTimerRef.current = 0;
            applyTransform(false, true);
          }, SCROLL_SHRINK_HOLD_MS);
        }
        offset = scrollOffsetRef.current;
      } else {
        clearShrink();
      }
      scrollOffsetRef.current = offset;
      next = `translate3d(0, ${-offset}px, 0)`;
    }

    if (next !== lastTransformRef.current) {
      const hadPrev = lastTransformRef.current.length > 0;
      lastTransformRef.current = next;
      if (skipAnimation || !prefs.motionEnabled) {
        content.style.transition = "none";
        content.style.transform = next;
        if (hadPrev) void content.offsetWidth;
      } else {
        content.style.transition = `transform ${prefs.motionDurationMs}ms ${prefs.motionEasing}`;
        content.style.transform = next;
      }
    }
  };

  useLayoutEffect(() => {
    const content = contentRef.current;
    if (!content) return;
    if (!text) {
      displayedRef.current = "";
      seenRef.current = "";
      scrollOffsetRef.current = 0;
      lastTransformRef.current = "translate3d(0, 0px, 0)";
      clearShrink();
      content.textContent = "";
      content.style.transform = lastTransformRef.current;
      return;
    }

    const isFirstPaint = !displayedRef.current;
    if (displayedRef.current !== text) {
      const prevText = seenRef.current;
      const min = Math.min(prevText.length, text.length);
      let prefix = 0;
      while (prefix < min && prevText[prefix] === text[prefix]) prefix += 1;
      let overlap = prefix;
      const searchFloor = Math.max(prefix, min - OVERLAP_SEARCH_MAX);
      for (let k = min; k > searchFloor; k -= 1) {
        if (prevText.endsWith(text.slice(0, k))) {
          overlap = k;
          break;
        }
      }
      const stable = text.slice(0, overlap);
      const fresh = text.slice(overlap);
      content.textContent = "";
      if (stable) content.appendChild(document.createTextNode(stable));
      if (fresh) {
        const span = document.createElement("span");
        if (prefs.fadeEnabled && fresh.length <= FRESH_FADE_MAX) {
          span.className = "sub-preview-fresh";
        }
        span.textContent = fresh;
        content.appendChild(span);
      }
      displayedRef.current = text;
      if (!prevText.startsWith(text)) seenRef.current = text;
    }
    applyTransform(isFirstPaint);
  }, [text, prefs.fadeEnabled, prefs.motionEnabled, prefs.motionDurationMs, prefs.motionEasing, isReplace]);

  // 样式尺寸、换行或模式变化时立刻按新盒尺寸重算落位，不拖滞
  useLayoutEffect(() => {
    clearShrink();
    scrollOffsetRef.current = 0;
    lastTransformRef.current = "";
    applyTransform(true, true);
  }, [layoutKey, isReplace]);

  useEffect(() => () => clearShrink(), []);

  if (!text) return null;

  const padY = translation ? 10 : 14;
  return (
    <div
      style={{
        position: "relative",
        width: blockWidth,
        maxWidth: blockWidth,
        height: flowHeight + padY * 2,
        padding: `${padY}px 22px`,
        borderRadius: prefs.rounded,
        background: hexToRgba(prefs.backgroundColor, prefs.backgroundOpacity),
        color: prefs.textColor,
        fontSize,
        fontWeight: 600,
        lineHeight: `${lineHeight}px`,
        fontFamily: `${subtitleFontStack(prefs.fontFamily)}, var(--font-sans)`,
        textAlign: "center",
        border: `1px solid rgba(255, 255, 255, ${translation ? 0.1 : 0.08})`,
        opacity: translation ? 0.92 : 1,
        overflow: "hidden",
        boxSizing: "border-box",
        wordBreak: "break-word",
        overflowWrap: "anywhere",
      }}
    >
      <div
        ref={flowRef}
        style={{
          position: "relative",
          height: flowHeight,
          overflow: "hidden",
        }}
      >
        <div
          ref={contentRef}
          style={{
            position: "absolute",
            left: 0,
            right: isReplace ? "auto" : 0,
            top: 0,
            whiteSpace: isReplace ? "nowrap" : "pre-wrap",
            overflowWrap: "anywhere",
            transform: "translate3d(0, 0, 0)",
            transition: prefs.motionEnabled
              ? `transform ${prefs.motionDurationMs}ms ${prefs.motionEasing}`
              : "none",
            willChange: "transform",
          }}
        />
      </div>
    </div>
  );
}

/**
 * 实时字幕右侧舞台：
 * - 「快速预览」按用户当前实际显示器的逻辑尺寸、DPI 缩放与屏幕比例 1:1 缩放呈现真实轨道动画；
 * - 「真实预览」调用原生桌面字幕窗口，舞台切为清晰指引。
 */
export function SubtitleLivePreview({
  active = true,
  prefs,
  running,
  previewActive,
  onSwitchQuick,
  onSwitchReal,
  extraAction,
}: {
  active?: boolean;
  prefs: SubtitlePrefs;
  running: boolean;
  previewActive: boolean;
  onSwitchQuick: () => void;
  onSwitchReal: () => void;
  extraAction?: React.ReactNode;
}) {
  const { t, locale } = useI18n();
  const filterConfig = useSubtitleFilterStore((s) => s.config);
  const monitor = useActualMonitorSize();
  const stageRef = useRef<HTMLDivElement>(null);
  const [stageWidth, setStageWidth] = useState(640);
  const elapsedRef = useRef(0);
  const [frame, setFrame] = useState<[string, string]>(() =>
    previewFrameAt(0, prefs.mode, prefs.lineCount, prefs.translationEnabled, prefs.translationLayout, locale),
  );

  const realPreviewActive = previewActive || running;

  useLayoutEffect(() => {
    if (!active) return;
    const el = stageRef.current;
    if (!el) return;
    const sync = () => {
      const next = el.clientWidth;
      if (next > 0) setStageWidth((prev) => (prev === next ? prev : next));
    };
    sync();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(sync);
    observer.observe(el);
    return () => observer.disconnect();
  }, [active, monitor.width, monitor.height]);

  useEffect(() => {
    const compute = (ms: number) =>
      previewFrameAt(ms, prefs.mode, prefs.lineCount, prefs.translationEnabled, prefs.translationLayout, locale);
    const updateFrame = (ms: number) => {
      const next = compute(ms);
      setFrame((prev) => (prev[0] === next[0] && prev[1] === next[1] ? prev : next));
    };
    updateFrame(elapsedRef.current);
    if (!active || realPreviewActive) return;
    const baseElapsed = elapsedRef.current;
    const started = performance.now();
    const timer = window.setInterval(() => {
      const nextElapsed = baseElapsed + (performance.now() - started);
      elapsedRef.current = nextElapsed;
      updateFrame(nextElapsed);
    }, 50);
    return () => window.clearInterval(timer);
  }, [active, realPreviewActive, prefs.mode, prefs.lineCount, prefs.translationEnabled, prefs.translationLayout, locale]);

  const [rawMain, rawTranslation] = frame;
  const isTranslationOnly = prefs.translationEnabled && prefs.translationLayout === "translationOnly";
  const mainKind = isTranslationOnly ? "translation" : "original";
  const hasEnabledRegex = filterConfig.enabled
    && filterConfig.rules.some((r) => r.enabled && r.mode !== "find" && Boolean(r.pattern));
  const [asyncFiltered, setAsyncFiltered] = useState<[string, string]>(() => [rawMain, rawTranslation]);

  useEffect(() => {
    if (!hasEnabledRegex) return;
    let cancelled = false;
    const opts = buildSubtitleFilterPreviewOptions(filterConfig);
    const shouldMain = mainKind === "original" ? filterConfig.filterOriginal : filterConfig.filterTranslation;
    const shouldTrans = filterConfig.filterTranslation;
    const runTrack = (text: string, enabled: boolean) => (
      enabled && text
        ? runLocalRules(text, filterConfig.rules, 200, opts).then((res) => res.text)
        : Promise.resolve(text)
    );
    void Promise.all([
      runTrack(rawMain, shouldMain),
      runTrack(rawTranslation, shouldTrans),
    ]).then(([nextMain, nextTrans]) => {
      if (!cancelled) setAsyncFiltered([nextMain, nextTrans]);
    });
    return () => { cancelled = true; };
  }, [hasEnabledRegex, rawMain, rawTranslation, mainKind, filterConfig]);

  const streamMain = hasEnabledRegex
    ? asyncFiltered[0]
    : applySubtitleFilterPreview(rawMain, filterConfig, mainKind);
  const streamTranslation = hasEnabledRegex
    ? asyncFiltered[1]
    : applySubtitleFilterPreview(rawTranslation, filterConfig, "translation");
  const translationFirst = prefs.translationEnabled && prefs.translationOrder === "translationFirst";

  // 与 src-tauri/src/application/subtitles/mod.rs::sync_presentation_with_prefs 逐行同源
  const scale = stageWidth / monitor.width;
  const fontSize = Math.round((monitor.height * prefs.fontSizePercent) / 100);
  const lineHeight = Math.round(fontSize * 1.38);
  const blockWidth = Math.round((monitor.width * prefs.widthPercent) / 100);
  const offsetY = Math.round((monitor.height * prefs.offsetYPercent) / 100);
  const visibleLines = prefs.mode === "replace" ? 1 : Math.max(1, prefs.lineCount);
  const flowHeight = lineHeight * visibleLines;
  const layoutKey = `${monitor.width}x${monitor.height}:${fontSize}:${blockWidth}:${visibleLines}:${prefs.fontFamily}`;

  const mainNode = (
    <PreviewTrackBlock
      key="source"
      text={streamMain}
      translation={false}
      prefs={prefs}
      blockWidth={blockWidth}
      flowHeight={flowHeight}
      fontSize={fontSize}
      lineHeight={lineHeight}
      layoutKey={layoutKey}
    />
  );
  const translationNode = prefs.translationEnabled && prefs.translationLayout === "bilingual" ? (
    <PreviewTrackBlock
      key="translation"
      text={streamTranslation}
      translation={true}
      prefs={prefs}
      blockWidth={blockWidth}
      flowHeight={flowHeight}
      fontSize={fontSize}
      lineHeight={lineHeight}
      layoutKey={layoutKey}
    />
  ) : null;

  return (
    <div className="flex w-full max-w-[640px] flex-col items-center gap-3.5">
      <div
        ref={stageRef}
        className="relative overflow-hidden rounded-[var(--radius-lg)] bg-[#0f172a] shadow-[var(--shadow-stage)]"
        style={{
          width: `min(100%, calc(min(68vh, 420px) * ${monitor.width / monitor.height}))`,
          aspectRatio: `${monitor.width} / ${monitor.height}`,
        }}
      >
        {running && (
          <span className="absolute top-3 left-3.5 z-20 inline-flex items-center gap-1.5 rounded-full bg-black/60 px-2.5 py-0.5 text-[11px] font-medium text-white backdrop-blur-md">
            <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--color-rec)]" aria-hidden />
            {t("subtitles.preview.runningBadge")}
          </span>
        )}

        <img
          src={SUBTITLE_BACKDROP_SRC}
          alt=""
          decoding="async"
          draggable={false}
          className="pointer-events-none absolute inset-0 h-full w-full select-none object-cover object-center"
        />

        <CrossSlide
          activeKey={realPreviewActive ? "real" : "quick"}
          direction={0}
          layout="fill"
          className="z-10 h-full w-full"
        >
          {realPreviewActive ? (
            <div className="flex h-full w-full items-center justify-center bg-black/32 px-6 backdrop-blur-[2px]">
              <div
                role="status"
                className="flex max-w-[340px] flex-col items-center gap-2 rounded-[var(--radius-md)] border border-white/15 bg-black/68 px-5 py-4 text-center text-white backdrop-blur-md"
              >
                <Monitor className="h-5 w-5 text-white/85" strokeWidth={1.7} aria-hidden />
                <p className="text-[13.5px] font-medium">
                  {running ? t("subtitles.preview.realRunningTitle") : t("subtitles.preview.realPreviewTitle")}
                </p>
                <p className="text-xs leading-relaxed text-white/75">
                  {t("subtitles.preview.realHint")}
                </p>
              </div>
            </div>
          ) : (
            <div className="relative h-full w-full">
              <div
                aria-label={t("subtitles.preview.stageAria")}
                className="pointer-events-none absolute top-0 left-0 flex flex-col items-center"
                style={{
                  width: monitor.width,
                  height: monitor.height,
                  transform: `scale(${scale})`,
                  transformOrigin: "top left",
                  justifyContent:
                    prefs.anchor === "top"
                      ? "flex-start"
                      : prefs.anchor === "center"
                        ? "center"
                        : "flex-end",
                  ["--sub-preview-fade-duration" as string]: `${prefs.fadeDurationMs}ms`,
                  ["--sub-preview-fade-easing" as string]: prefs.fadeEasing,
                }}
              >
                <div
                  className="flex flex-col items-center"
                  style={{
                    width: blockWidth,
                    gap: 10,
                    marginTop: prefs.anchor === "top" ? offsetY : undefined,
                    marginBottom: prefs.anchor === "bottom" ? offsetY : undefined,
                    transform: prefs.anchor === "center" ? `translateY(${offsetY}px)` : undefined,
                  }}
                >
                  {translationFirst ? (
                    <>
                      {translationNode}
                      {mainNode}
                    </>
                  ) : (
                    <>
                      {mainNode}
                      {translationNode}
                    </>
                  )}
                </div>
              </div>
            </div>
          )}
        </CrossSlide>
      </div>

      <div className="flex items-center justify-center gap-2.5">
        <div
          role="group"
          aria-label={t("subtitles.preview.modeGroupAria")}
          className="inline-flex h-[30px] items-center gap-0.5 rounded-[7px] border border-[var(--color-line)] bg-[var(--color-track)] p-[2px]"
        >
          <button
            type="button"
            aria-pressed={!realPreviewActive}
            disabled={running}
            onClick={onSwitchQuick}
            className={cn(
              "inline-flex h-full cursor-pointer items-center rounded-[5px] border px-3 text-xs transition-colors duration-[var(--dur-base)] disabled:cursor-not-allowed disabled:opacity-45",
              !realPreviewActive
                ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
            )}
          >
            {t("subtitles.preview.quickMode")}
          </button>
          <button
            type="button"
            aria-pressed={realPreviewActive}
            onClick={onSwitchReal}
            className={cn(
              "inline-flex h-full cursor-pointer items-center gap-1.5 rounded-[5px] border px-3 text-xs transition-colors duration-[var(--dur-base)]",
              realPreviewActive
                ? "border-[var(--color-line-strong)] bg-[var(--color-seg-active)] font-medium text-[var(--color-seg-active-fg)] shadow-[var(--shadow-sm)]"
                : "border-transparent text-[var(--color-fg-muted)] hover:text-[var(--color-fg)]",
            )}
          >
            {t("subtitles.preview.realMode")}
          </button>
        </div>
        {extraAction}
      </div>
    </div>
  );
}
