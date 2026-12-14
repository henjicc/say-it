import { StrictMode, useEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import { createRoot } from "react-dom/client";
import { AlertTriangle, Check, Clipboard, CornerDownLeft, Mic, X } from "lucide-react";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd, type FloatingOrbSettings } from "@/lib/tauri";
import { useCuePlayback } from "@/hooks/useCuePlayback";
import { OrbWaveform } from "@/floating-orb/OrbWaveform";
import { useErrorDetailsDialog } from "@/floating-orb/useErrorDetailsDialog";
import { useOrbStroke } from "@/floating-orb/useOrbStroke";
import { WAVE_BAR_COUNT } from "@/floating-orb/waveform";
import { applySystemGlassToDocument } from "@/store/useThemeStore";
import { useEntryTheme } from "@/hooks/useEntryTheme";
import { useEntryLocale } from "@/hooks/useEntryLocale";
import { tFor, useT, type Locale } from "@/i18n";
import {
  DEFAULT_FLOATING_ORB_APPEARANCE,
  floatingOrbCanDrag,
  floatingOrbClickAction,
  floatingOrbContextAction,
  floatingOrbLabel,
  floatingOrbWaveScale,
  normalizeFloatingOrbAppearance,
  shouldStartOrbDrag,
  shouldHandleOrbClick,
  type FloatingOrbAppearance,
  type OrbPhase,
} from "@/floating-orb/interaction";
import "@/index.css";
import "@/floating-orb.css";

interface OrbStatePayload {
  phase?: OrbPhase;
  message?: string | null;
  transient?: boolean;
  canSubmit?: boolean;
}

interface WaveformPayload {
  active?: boolean;
  level?: number;
  peaks?: number[];
}

const EMPTY_WAVEFORM = { level: 0, peaks: [] as number[] };
const resolveOrbWindowTitle = (locale: Locale) => tFor(locale, "assistant.orbWindowTitle");

function clampLevel(value: unknown): number {
  return Math.max(0, Math.min(1, Number(value) || 0));
}

function FloatingOrbApp() {
  const orb = useRef<HTMLButtonElement>(null);
  const strokeWidth = useOrbStroke(orb);
  const [phase, setPhase] = useState<OrbPhase>("idle");
  const phaseRef = useRef<OrbPhase>("idle");
  const [message, setMessage] = useState("");
  const [transient, setTransient] = useState(false);
  const [canSubmit, setCanSubmit] = useState(false);
  const [hovering, setHovering] = useState(false);
  const [waveform, setWaveform] = useState(EMPTY_WAVEFORM);
  const [appearance, setAppearance] = useState<FloatingOrbAppearance>(
    DEFAULT_FLOATING_ORB_APPEARANCE,
  );
  const pointer = useRef({ id: -1, x: 0, y: 0, dragging: false });
  const dragged = useRef(false);
  const showErrorDetails = useErrorDetailsDialog();
  useEntryTheme();
  useEntryLocale(resolveOrbWindowTitle);
  const t = useT();

  useEffect(() => {
    void cmd<FloatingOrbSettings>(CMD.getFloatingOrbSettings)
      .then((settings) => setAppearance(normalizeFloatingOrbAppearance(settings)))
      .catch(() => undefined);
  }, []);

  useTauriEvent<Partial<FloatingOrbAppearance>>(EVT.floatingOrbConfig, (payload) => {
    const next = normalizeFloatingOrbAppearance(payload);
    setAppearance(next);
    applySystemGlassToDocument(next);
  });

  useEffect(() => {
    applySystemGlassToDocument(appearance);
  }, [appearance.glassEnabled, appearance.glassTint]);

  // 悬浮球常年悬停在其它前台应用之上，macOS 只把持续的鼠标移动/进入/
  // 离开事件派发给当前前台应用的窗口，原生 CSS :hover 因此平时完全不
  // 生效，只有按住拖动时才会因为 mouseDragged 顺带触发、松手后又没有
  // 后续事件把它清掉。后端改用轮询真实指针位置来判断悬停，这里只是
  // 被动接收结果、切一个 class，不再依赖 :hover。
  useTauriEvent<boolean>("floating-orb-hover", setHovering);

  useTauriEvent<OrbStatePayload>("floating-orb-state", (payload) => {
    const next = payload.phase || "idle";
    const previous = phaseRef.current;
    phaseRef.current = next;
    setPhase(next);
    setMessage(payload.message || "");
    setTransient(payload.transient === true);
    setCanSubmit(payload.canSubmit === true);
    if (next !== "recording" || previous !== "recording") {
      setWaveform(EMPTY_WAVEFORM);
    }
  });

  useTauriEvent<WaveformPayload>(EVT.indicatorWaveform, (payload) => {
    // 状态与音频事件可能在同一批渲染前到达，使用即时投影拒绝停止后的迟到帧。
    if (phaseRef.current !== "recording" || !payload.active) {
      setWaveform(EMPTY_WAVEFORM);
      return;
    }
    const peaks = Array.isArray(payload.peaks)
      ? payload.peaks.map((value) => floatingOrbWaveScale(clampLevel(value))).slice(-WAVE_BAR_COUNT)
      : [];
    setWaveform({ level: floatingOrbWaveScale(clampLevel(payload.level)), peaks });
  }, true, "floating-orb");

  useCuePlayback(EVT.indicatorPlayCue, "floating-orb");

  const onPointerDown = (event: PointerEvent<HTMLButtonElement>) => {
    if (!floatingOrbCanDrag(phase) || event.button !== 0) return;
    dragged.current = false;
    pointer.current = {
      id: event.pointerId,
      x: event.screenX,
      y: event.screenY,
      dragging: false,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const onPointerMove = (event: PointerEvent<HTMLButtonElement>) => {
    const current = pointer.current;
    if (!floatingOrbCanDrag(phase) || current.id !== event.pointerId || current.dragging) return;
    if (!shouldStartOrbDrag(event.screenX - current.x, event.screenY - current.y)) return;
    current.dragging = true;
    dragged.current = true;
    void cmd(CMD.floatingOrbStartDragging).catch(() => undefined);
  };

  const onPointerUp = (event: PointerEvent<HTMLButtonElement>) => {
    const current = pointer.current;
    if (current.id !== event.pointerId) return;
    pointer.current = { id: -1, x: 0, y: 0, dragging: false };
  };

  const activate = () => {
    const action = floatingOrbClickAction(phase, canSubmit);
    if (action === "activate") {
      void cmd(CMD.floatingOrbActivate).catch(() => undefined);
    } else if (action === "stop") {
      void cmd(CMD.floatingOrbStop).catch(() => undefined);
    } else if (action === "submit") {
      void cmd(CMD.floatingOrbSubmitEnter).catch(() => undefined);
    } else if (action === "showError") {
      void showErrorDetails(message).catch((error) => {
        console.error("[floating-orb] 打开错误详情失败", error);
      });
    }
  };

  const label = phase === "idle"
    ? t("assistant.orb.idleLabel")
    : phase === "busy"
      ? t("assistant.orb.busyLabel")
      : floatingOrbLabel(phase, message);
  const waveformBars = Array.from(
    { length: WAVE_BAR_COUNT },
    (_, index) => waveform.peaks[index] ?? waveform.level,
  );
  const loading = phase === "positioning"
    || phase === "processing"
    || phase === "smartProcessing"
    || phase === "submitting";
  const interactive = floatingOrbClickAction(phase, canSubmit) !== null;
  // 左键没有动作时仍要能右键取消、拖动，所以只在三者都没有时才禁用。
  const takesPointer = interactive
    || floatingOrbCanDrag(phase)
    || floatingOrbContextAction(phase, canSubmit, transient) !== null;
  const title = phase === "idle"
    ? transient ? label : t("assistant.orb.idleTitle")
    : phase === "success" && canSubmit
      ? t("assistant.orb.submitTitle")
      : phase === "error"
        ? t("assistant.orb.errorTitle")
        : label;

  return (
    <button
      ref={orb}
      type="button"
      className={`floating-orb ${phase}${transient ? " transient" : ""}${appearance.glassEnabled ? " glass" : ""}${hovering ? " hover-tracked" : ""}`}
      style={{
        "--orb-stroke-width": `${strokeWidth}px`,
        "--orb-opacity": appearance.opacity / 100,
        "--orb-glass-tint": `${appearance.glassTint}%`,
        "--orb-glass-border": `${appearance.glassBorder}%`,
      } as CSSProperties}
      disabled={!takesPointer}
      aria-disabled={!interactive}
      aria-label={phase === "recording" ? t("assistant.orb.stopRecordingAria") : phase === "error" ? title : phase === "success" && canSubmit ? t("assistant.orb.submitTitle") : label}
      aria-haspopup={phase === "error" ? "dialog" : undefined}
      title={title}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => {
        pointer.current = { id: -1, x: 0, y: 0, dragging: false };
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        const action = floatingOrbContextAction(phase, canSubmit, transient);
        if (action === "dismissError") {
          void cmd(CMD.floatingOrbDismissError).catch((error) => {
            console.error("[floating-orb] 清除错误提示失败", error);
          });
        } else if (action === "cancel") {
          void cmd(CMD.floatingOrbCancel).catch(() => undefined);
        } else if (action === "dismissSubmit") {
          void cmd(CMD.floatingOrbDismissSubmitEnter).catch(() => undefined);
        } else if (action === "menu") {
          void cmd(CMD.showFloatingOrbMenu).catch(() => undefined);
        }
      }}
      onClick={(event) => {
        const handle = shouldHandleOrbClick(event.detail, dragged.current);
        dragged.current = false;
        if (handle) activate();
      }}
    >
      {phase === "recording" ? (
        <OrbWaveform levels={waveformBars} />
      ) : (
        <span className="orb-icon-shell" aria-hidden>
          {loading || phase === "busy" ? (
            <span key={phase} className="orb-spinner" />
          ) : phase === "success" ? (
            canSubmit ? (
              <CornerDownLeft className="orb-state-icon" />
            ) : (
              <Check className="orb-state-icon" />
            )
          ) : phase === "submitted" ? (
            <CornerDownLeft className="orb-state-icon" />
          ) : phase === "fallback" ? (
            <Clipboard className="orb-state-icon" />
          ) : phase === "cancelled" ? (
            <X className="orb-state-icon" />
          ) : phase === "error" ? (
            <AlertTriangle className="orb-state-icon" />
          ) : (
            <Mic className="orb-state-icon" />
          )}
        </span>
      )}
      <span className="orb-sr-only" aria-live="polite">{label}</span>
    </button>
  );
}

createRoot(document.getElementById("floating-orb-root")!).render(
  <StrictMode>
    <PageErrorBoundary>
      <FloatingOrbApp />
    </PageErrorBoundary>
  </StrictMode>,
);
