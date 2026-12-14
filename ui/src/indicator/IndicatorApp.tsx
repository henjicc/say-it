import { useEffect, useRef, useState, type PointerEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AlertTriangle, ClipboardCheck, Lock, LockOpen, RotateCw, X } from "lucide-react";
import { CMD, EVT, cmd, cmdSilent, emitEvent } from "@/lib/tauri";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { useCuePlayback } from "@/hooks/useCuePlayback";
import { useEntryLocale } from "@/hooks/useEntryLocale";
import { tFor, useT, type Locale, type MessageKey } from "@/i18n";
import { subtitleFontStack } from "@/lib/platform";
import { OrbWaveform } from "@/floating-orb/OrbWaveform";
import { floatingOrbWaveScale } from "@/floating-orb/interaction";

const resolveIndicatorWindowTitle = (locale: Locale) => tFor(locale, "assistant.indicatorWindowTitle");

type Phase = "hidden" | "recording" | "processing" | "smartProcessing" | "fallback" | "subtitle" | "error";
type IndicatorMode = "dictation" | "subtitle";

interface SubtitleConfig {
  displayMode?: "scroll" | "replace";
  fontFamily?: string;
  fontSize?: number;
  lineCount?: number;
  textColor?: string;
  backgroundColor?: string;
  rounded?: number;
  width?: number;
  windowWidth?: number;
  windowHeight?: number;
  anchor?: "top" | "center" | "bottom";
  offsetY?: number;
  motionEnabled?: boolean;
  motionDurationMs?: number;
  motionEasing?: string;
  fadeEnabled?: boolean;
  fadeDurationMs?: number;
  fadeEasing?: string;
  translationEnabled?: boolean;
  translationLayout?: "bilingual" | "translationOnly";
  translationOrder?: "sourceFirst" | "translationFirst";
  clickThrough?: boolean;
}

const LABEL_KEYS: Record<Exclude<Phase, "hidden">, MessageKey> = {
  recording: "assistant.indicator.recording",
  processing: "assistant.indicator.processing",
  smartProcessing: "assistant.indicator.smartProcessing",
  fallback: "assistant.indicator.fallback",
  subtitle: "assistant.indicator.subtitle",
  error: "assistant.indicator.error",
};

/** 处理阶段：识别结束后依次经过智能处理、本地规则，再输出到光标。 */
const STAGE_KEYS = [
  "assistant.indicator.stage.recognize",
  "assistant.indicator.stage.process",
  "assistant.indicator.stage.rules",
  "assistant.indicator.stage.output",
] as const satisfies readonly MessageKey[];
const ACTIVE_STAGE: Partial<Record<Phase, number>> = { processing: 0, smartProcessing: 1 };

const INDICATOR_WAVE_BAR_COUNT = 9;

function resampleWaveLevels(levels: number[], fallback: number) {
  if (levels.length === 0) return Array(INDICATOR_WAVE_BAR_COUNT).fill(fallback) as number[];
  if (levels.length === 1) return Array(INDICATOR_WAVE_BAR_COUNT).fill(levels[0]) as number[];
  return Array.from({ length: INDICATOR_WAVE_BAR_COUNT }, (_, index) => {
    const position = index * (levels.length - 1) / (INDICATOR_WAVE_BAR_COUNT - 1);
    const lower = Math.floor(position);
    const upper = Math.min(levels.length - 1, Math.ceil(position));
    const progress = position - lower;
    return levels[lower] + (levels[upper] - levels[lower]) * progress;
  });
}

const MAX_RENDER_CHARS = 20000;
const FRESH_FADE_MAX = 10;
const OVERLAP_SEARCH_MAX = 200;
/** 实时识别的中间结果常把末尾改短一行又马上长回来；滚动位置变高立即跟上，变低要持续这么久才回落。 */
const SCROLL_SHRINK_HOLD_MS = 600;

/**
 * 一路独立的字幕文本轨道：管理"稳定前缀 + 新增高亮 + 滚动/平移定位"的整套渲染逻辑。
 * 原文、译文各用一份自己的轨道（各自的 DOM/状态互不影响），行为完全一致。
 */
function useTextTrack(isReplaceMode: boolean) {
  const textElRef = useRef<HTMLDivElement>(null);
  const textFlowRef = useRef<HTMLDivElement>(null);
  const textContentRef = useRef<HTMLDivElement>(null);

  const [hasText, setHasText] = useState(false);
  const pendingText = useRef("");
  const displayedText = useRef("");
  /** 本段显示过的最长文本：末尾被改短再长回来时，显示过的字不再淡入。 */
  const seenText = useRef("");
  const renderFrame = useRef(0);
  const lastTransform = useRef("");
  const scrollOffset = useRef(0);
  const scrollShrinkTimer = useRef(0);
  /** 等待回落的目标位置；目标又变了就重新计时，回落到的必须是持续了保持时间的位置。 */
  const scrollShrinkTarget = useRef(0);

  const paintText = (next: string) => {
    const content = textContentRef.current;
    if (!content) return;
    const prevText = seenText.current;
    const min = Math.min(prevText.length, next.length);
    let prefix = 0;
    while (prefix < min && prevText[prefix] === next[prefix]) prefix += 1;
    let overlap = prefix;
    const searchFloor = Math.max(prefix, min - OVERLAP_SEARCH_MAX);
    for (let k = min; k > searchFloor; k -= 1) {
      if (prevText.endsWith(next.slice(0, k))) {
        overlap = k;
        break;
      }
    }
    const stable = next.slice(0, overlap);
    const fresh = next.slice(overlap);
    content.textContent = "";
    if (stable) content.appendChild(document.createTextNode(stable));
    if (fresh) {
      const span = document.createElement("span");
      if (fresh.length <= FRESH_FADE_MAX) span.className = "fresh";
      span.textContent = fresh;
      content.appendChild(span);
    }
    displayedText.current = next;
    if (!prevText.startsWith(next)) seenText.current = next;
  };

  const clearScrollShrink = () => {
    window.clearTimeout(scrollShrinkTimer.current);
    scrollShrinkTimer.current = 0;
  };

  const applyScroll = (skipAnimation = false, allowShrink = false) => {
    const content = textContentRef.current;
    const flow = textFlowRef.current;
    if (!content || !flow) return;
    let next: string;
    if (isReplaceMode) {
      // 单句替换模式强制单行不换行，靠左右平移展示：句子短时居中，
      // 超出框宽后贴右边显示最新内容、旧内容向左流出，避免像滚动模式那样整句被上下顶掉。
      const overflow = content.scrollWidth - flow.clientWidth;
      const offset = overflow > 0 ? -overflow : (flow.clientWidth - content.scrollWidth) / 2;
      next = `translate3d(${offset}px, 0, 0)`;
    } else {
      // 滚动累积模式框高只留固定行数，但内容可能超出；
      // 这里统一按溢出量向上滚动，让最新说的内容始终留在可见区域内，不会被锁在框顶而"卡住不更新"。
      const overflow = content.scrollHeight - flow.clientHeight;
      let offset = overflow > 0 ? overflow : 0;
      if (offset < scrollOffset.current && !skipAnimation && !allowShrink) {
        if (!scrollShrinkTimer.current || scrollShrinkTarget.current !== offset) {
          clearScrollShrink();
          scrollShrinkTarget.current = offset;
          scrollShrinkTimer.current = window.setTimeout(() => {
            scrollShrinkTimer.current = 0;
            applyScroll(false, true);
          }, SCROLL_SHRINK_HOLD_MS);
        }
        offset = scrollOffset.current;
      } else {
        clearScrollShrink();
      }
      scrollOffset.current = offset;
      next = `translate3d(0, ${-offset}px, 0)`;
    }
    if (next !== lastTransform.current) {
      lastTransform.current = next;
      if (skipAnimation) {
        // 从空白刚出现第一个词时，直接落位到目标位置（如居中），不要让 CSS transition
        // 把它从上一次残留的 transform（左对齐的 0,0）动画着"飞"过去。
        const prevTransition = content.style.transition;
        content.style.transition = "none";
        content.style.transform = next;
        void content.offsetWidth;
        content.style.transition = prevTransition;
      } else {
        content.style.transform = next;
      }
    }
  };

  const resetText = () => {
    pendingText.current = "";
    displayedText.current = "";
    seenText.current = "";
    scrollOffset.current = 0;
    clearScrollShrink();
    setHasText(false);
    if (textContentRef.current) {
      textContentRef.current.textContent = "";
      textContentRef.current.classList.remove("swap-in");
      lastTransform.current = "translate3d(0, 0px, 0)";
      textContentRef.current.style.transform = lastTransform.current;
    }
    textElRef.current?.classList.add("empty");
  };

  const renderText = (nextText: string) => {
    if (!nextText) {
      if (renderFrame.current) {
        cancelAnimationFrame(renderFrame.current);
        renderFrame.current = 0;
      }
      resetText();
      return;
    }
    setHasText(true);
    pendingText.current =
      nextText.length > MAX_RENDER_CHARS
        ? nextText.slice(-MAX_RENDER_CHARS).replace(/^\s+/, "")
        : nextText;
    textElRef.current?.classList.remove("empty");
    if (renderFrame.current) return;
    renderFrame.current = requestAnimationFrame(() => {
      renderFrame.current = 0;
      const isFirstPaint = !displayedText.current && !!pendingText.current;
      if (displayedText.current !== pendingText.current) {
        paintText(pendingText.current);
      }
      applyScroll(isFirstPaint);
    });
  };

  const swapText = (nextText: string) => {
    const content = textContentRef.current;
    displayedText.current = "";
    seenText.current = "";
    if (content) {
      content.textContent = "";
      content.classList.remove("swap-in");
      void content.offsetWidth;
      content.classList.add("swap-in");
    }
    renderText(nextText);
  };

  useEffect(() => {
    return () => {
      if (renderFrame.current) cancelAnimationFrame(renderFrame.current);
    };
  }, []);

  // 待回落的计时器按排队时的显示模式写位移；切换模式或卸载时丢弃。
  useEffect(() => clearScrollShrink, [isReplaceMode]);

  return { textElRef, textFlowRef, textContentRef, hasText, renderText, swapText, resetText };
}

export function IndicatorApp() {
  useEntryLocale(resolveIndicatorWindowTitle);
  const t = useT();
  const [phase, setPhase] = useState<Phase>("hidden");
  const [mode, setMode] = useState<IndicatorMode>("dictation");
  const [subtitleConfig, setSubtitleConfig] = useState<SubtitleConfig>({});
  const [subtitleLocked, setSubtitleLocked] = useState(false);
  const [waveform, setWaveform] = useState({ active: false, level: 0, peaks: [] as number[] });
  const [errorState, setErrorState] = useState({ message: "", canUseRawText: false });
  const [errorActionBusy, setErrorActionBusy] = useState(false);

  const isReplaceMode = mode === "subtitle" && subtitleConfig.displayMode === "replace";
  // 双语模式下译文与原文共用同一套"滚动累积/单句替换"规则，行为保持一致。
  const original = useTextTrack(isReplaceMode);
  const translation = useTextTrack(isReplaceMode);

  const stateReady = useTauriEvent<{ state?: Phase }>(EVT.indicatorState, (payload) => {
    const next = payload.state || "hidden";
    setPhase(next);
    if (next === "hidden") {
      original.resetText();
      translation.resetText();
      setWaveform({ active: false, level: 0, peaks: [] });
      setErrorState({ message: "", canUseRawText: false });
      setErrorActionBusy(false);
    }
  }, true, undefined, true);

  useTauriEvent<{ message?: string; canUseRawText?: boolean }>(EVT.indicatorError, (payload) => {
    setErrorState({
      message: payload.message || "",
      canUseRawText: !!payload.canUseRawText,
    });
    setErrorActionBusy(false);
  });

  useCuePlayback(EVT.indicatorPlayCue, "dictation-indicator");

  const textReady = useTauriEvent<{ text?: string; fade?: boolean }>(EVT.indicatorText, (payload) => {
    payload.fade ? original.swapText(payload.text || "") : original.renderText(payload.text || "");
  }, true, undefined, true);

  const translationReady = useTauriEvent<{ text?: string }>(EVT.indicatorTranslation, (payload) => {
    translation.renderText(payload.text || "");
  }, true, undefined, true);

  useTauriEvent<{ active?: boolean; level?: number; peaks?: number[] }>(EVT.indicatorWaveform, (payload) => {
    if (!payload.active) {
      setWaveform({ active: false, level: 0, peaks: [] });
      return;
    }
    // 复用悬浮球那套感知响度曲线（floatingOrbWaveScale），和悬浮球波形观感保持一致。
    const peaks = Array.isArray(payload.peaks)
      ? payload.peaks.map((value) => floatingOrbWaveScale(Number(value) || 0))
      : [];
    setWaveform({ active: true, level: floatingOrbWaveScale(Number(payload.level) || 0), peaks });
  }, true, "dictation-indicator");

  const configReady = useTauriEvent<{ mode?: IndicatorMode; subtitle?: SubtitleConfig }>(EVT.indicatorConfig, (payload) => {
    setMode(payload.mode || "dictation");
    if (payload.subtitle) setSubtitleConfig(payload.subtitle);
    if (payload.mode !== "subtitle") setSubtitleLocked(false);
  }, true, undefined, true);

  useEffect(() => {
    // 按需创建的 WebView 可能错过首次投影；全部订阅就绪后向 Rust 重取当前状态。
    if (stateReady && textReady && translationReady && configReady) {
      void cmdSilent(CMD.syncSubtitlePresentation, { rehydrate: true });
    }
  }, [stateReady, textReady, translationReady, configReady]);

  useEffect(() => {
    const isMod = (code: string) =>
      code.startsWith("Control") ||
      code.startsWith("Shift") ||
      code.startsWith("Alt") ||
      code.startsWith("Meta");
    const onKeydown = (event: KeyboardEvent) => {
      if (isMod(event.code)) return;
      emitEvent(EVT.indicatorKeydown, {
        code: event.code,
        ctrlKey: event.ctrlKey,
        shiftKey: event.shiftKey,
        altKey: event.altKey,
        metaKey: event.metaKey,
      });
    };
    const onKeyup = (event: KeyboardEvent) => {
      if (isMod(event.code)) return;
      emitEvent(EVT.indicatorKeyup, { code: event.code });
    };
    window.addEventListener("keydown", onKeydown, true);
    window.addEventListener("keyup", onKeyup, true);
    return () => {
      window.removeEventListener("keydown", onKeydown, true);
      window.removeEventListener("keyup", onKeyup, true);
    };
  }, []);

  const pillPhase = phase === "hidden" ? "recording" : phase;
  const pillVisualPhase = pillPhase === "smartProcessing" ? "processing" : pillPhase;
  const activeStage = ACTIVE_STAGE[pillPhase];
  const visible = phase !== "hidden";
  const isNoMotion = mode === "subtitle" && subtitleConfig.motionEnabled === false;
  const isNoFade = mode === "subtitle" && subtitleConfig.fadeEnabled === false;
  const showWaveform = mode === "dictation" && phase === "recording" && waveform.active;
  const waveformBars = resampleWaveLevels(waveform.peaks, waveform.level);
  const showTranslationRow =
    mode === "subtitle" && subtitleConfig.translationEnabled && subtitleConfig.translationLayout === "bilingual";
  const translationFirst = subtitleConfig.translationOrder === "translationFirst";
  const subtitleStyle =
    mode === "subtitle"
      ? ({
          "--subtitle-font-size": `${subtitleConfig.fontSize || 28}px`,
          "--subtitle-line-height": `${Math.round((subtitleConfig.fontSize || 28) * 1.38)}px`,
          "--subtitle-lines": subtitleConfig.lineCount || 2,
          "--subtitle-width": `${subtitleConfig.width || 880}px`,
          "--subtitle-text": subtitleConfig.textColor || "#fff",
          "--subtitle-bg": subtitleConfig.backgroundColor || "rgba(5, 7, 10, 0.72)",
          "--subtitle-radius": `${subtitleConfig.rounded ?? 18}px`,
          "--subtitle-font": subtitleFontStack(subtitleConfig.fontFamily),
          "--subtitle-motion-duration": `${subtitleConfig.motionDurationMs ?? 120}ms`,
          "--subtitle-motion-easing": subtitleConfig.motionEasing || "ease-out",
          "--subtitle-fade-duration": `${subtitleConfig.fadeDurationMs ?? 180}ms`,
          "--subtitle-fade-easing": subtitleConfig.fadeEasing || "ease-out",
        } as React.CSSProperties)
      : undefined;

  const translationBlock = showTranslationRow && (
    <div id="translation-text" ref={translation.textElRef} className="empty">
      <div id="translation-text-flow" ref={translation.textFlowRef}>
        <div id="translation-text-content" ref={translation.textContentRef} />
      </div>
    </div>
  );

  const handleSubtitlePointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (mode !== "subtitle" || subtitleLocked || event.button !== 0) return;
    const target = event.target as HTMLElement;
    if (target.closest(".subtitle-controls")) return;
    getCurrentWindow().startDragging();
  };

  const resetSubtitlePosition = () => {
    if (!subtitleConfig.windowWidth || !subtitleConfig.windowHeight) return;
    cmdSilent(CMD.setIndicatorLayout, {
      width: subtitleConfig.windowWidth,
      height: subtitleConfig.windowHeight,
      anchor: subtitleConfig.anchor || "bottom",
      offsetY: subtitleConfig.offsetY ?? 36,
    });
  };

  const closeSubtitles = () => {
    void cmdSilent(CMD.subtitleStop);
  };

  const handleErrorAction = async (useRawText: boolean) => {
    if (errorActionBusy) return;
    setErrorActionBusy(true);
    try {
      await cmd(useRawText ? CMD.dictationUseRawText : CMD.dictationCancel);
    } catch (error) {
      setErrorState((current) => ({
        ...current,
        message: t("assistant.indicator.actionFailed", { error: String(error) }),
      }));
      setErrorActionBusy(false);
    }
  };

  return (
    <div
      id="wrap"
      className={
        mode === "subtitle"
          ? `subtitle-mode${isReplaceMode ? " subtitle-replace" : ""}${isNoMotion ? " no-motion" : ""}${isNoFade ? " no-fade" : ""}`
          : "dictation-mode"
      }
      style={{ display: visible ? "flex" : "none", ...subtitleStyle }}
    >
      {translationFirst && translationBlock}
      <div id="text" ref={original.textElRef} className="empty" onPointerDown={handleSubtitlePointerDown}>
        {mode === "subtitle" && original.hasText && !subtitleConfig.clickThrough && (
          <div className="subtitle-controls" aria-label={t("assistant.indicator.subtitleControlsAria")}>
            <button
              type="button"
              className={subtitleLocked ? "active" : ""}
              aria-label={subtitleLocked ? t("assistant.indicator.unlockSubtitleAria") : t("assistant.indicator.lockSubtitleAria")}
              title={subtitleLocked ? t("assistant.indicator.unlock") : t("assistant.indicator.lock")}
              onClick={() => setSubtitleLocked((locked) => !locked)}
            >
              {subtitleLocked ? <Lock className="h-4 w-4" aria-hidden /> : <LockOpen className="h-4 w-4" aria-hidden />}
            </button>
            <button type="button" aria-label={t("assistant.indicator.resetSubtitleAria")} title={t("assistant.indicator.reset")} onClick={resetSubtitlePosition}>
              <RotateCw className="h-4 w-4" aria-hidden />
            </button>
            <button type="button" aria-label={t("assistant.indicator.closeSubtitleAria")} title={t("assistant.indicator.close")} onClick={closeSubtitles}>
              <X className="h-4 w-4" aria-hidden />
            </button>
          </div>
        )}
        <div id="text-flow" ref={original.textFlowRef}>
          <div id="text-content" ref={original.textContentRef} />
        </div>
      </div>
      {!translationFirst && translationBlock}
      {mode === "dictation" && phase === "error" && (
        <div id="error-panel" role="alert" aria-live="assertive">
          <div className="error-summary">
            <AlertTriangle aria-hidden="true" />
            <span>{errorState.message || t("assistant.indicator.unknownError")}</span>
          </div>
          <div className="error-actions">
            <button type="button" disabled={errorActionBusy} onClick={() => void cmd(CMD.openHistoryWindow)}>{t("assistant.indicator.openHistory")}</button>
            {errorState.canUseRawText && (
              <button
                type="button"
                className="primary"
                disabled={errorActionBusy}
                onClick={() => void handleErrorAction(true)}
              >
                {t("assistant.indicator.useRawText")}
              </button>
            )}
            <button
              type="button"
              disabled={errorActionBusy}
              onClick={() => void handleErrorAction(false)}
            >
              {errorState.canUseRawText ? t("assistant.indicator.cancel") : t("assistant.indicator.close")}
            </button>
          </div>
        </div>
      )}
      {mode === "dictation" && phase === "fallback" && (
        <div id="fallback-panel" role="status" aria-live="polite">
          <ClipboardCheck aria-hidden="true" />
          <span>{t("assistant.indicator.fallback")}</span>
        </div>
      )}
      {pillPhase !== "subtitle" && pillPhase !== "fallback" && (
        <div className={`pill ${pillVisualPhase}${showWaveform ? " pill-wave" : ""}`} id="pill">
          {showWaveform ? (
            <OrbWaveform levels={waveformBars} variant="dense" />
          ) : activeStage !== undefined ? (
            <span className="stages" role="status" aria-label={t(LABEL_KEYS[pillPhase])}>
              {STAGE_KEYS.map((stageKey, index) => (
                <span key={stageKey} className={index < activeStage ? "done" : index === activeStage ? "active" : undefined}>
                  {t(stageKey)}
                </span>
              ))}
            </span>
          ) : (
            <>
              <span className="dot" />
              <span className="label" id="label">
                {t(LABEL_KEYS[pillPhase])}
              </span>
            </>
          )}
        </div>
      )}
    </div>
  );
}
