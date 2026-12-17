import { useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Modal } from "@/components/ui/Modal";
import { setupStatusQuery } from "@/features/app/pageQueries";
import { PermissionCallout } from "@/features/onboarding/PermissionCallout";
import { useMacPermissionAutoRefresh } from "@/features/onboarding/permissions";
import { setQueryData } from "@/hooks/useCachedQuery";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd, type SetupStatus } from "@/lib/tauri";
import { useDictationStore, type DictationPhase } from "@/store/useDictationStore";
import "./FeatureDemo.css";

export type FeatureDemoKind = "dictate" | "translate" | "edit" | "ask" | "polish" | "orb" | "shake" | "shakeDirect";

/** 波形条高度：左侧几根渐隐，与原生胶囊一致。 */
const WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const WAVE_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];
const ORB_WAVE = [6, 12, 16, 10, 5];
const LOOP_S = 8;
/** 悬浮球画面：输入框在示意区里上下居中，球放在输入框里文字的后面，和实际用法一致。 */
const LOW_INPUT_TOP = 58;
/** 实时文字逐字出现的时段（占一轮的百分比），与 CSS 的说话阶段对齐。 */
const SAY_SPAN: [number, number] = [22, 46];
const ANSWER_SPAN: [number, number] = [68, 82];

const MIC_PATH = ["M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3Z", "M19 10v2a7 7 0 0 1-14 0v-2", "M12 19v3"];

/** 智能处理示意的一段文字：原样保留，或在第 slot 个时刻（1–4，见 CSS）被删掉或改写。 */
type Edit = string | { from: string; to?: string; slot: 1 | 2 | 3 | 4 };

type TranslateFn = ReturnType<typeof useT>;

function polishPartsOf(t: TranslateFn): Edit[] {
  const parts: Edit[] = [
    { from: t("onboarding.demo.polish.slot1From"), slot: 1 },
    t("onboarding.demo.polish.text1"),
    { from: t("onboarding.demo.polish.slot2From"), slot: 2 },
    t("onboarding.demo.polish.text2"),
    { from: t("onboarding.demo.polish.slot3From"), to: t("onboarding.demo.polish.slot3To"), slot: 3 },
    t("onboarding.demo.polish.text3"),
    { from: t("onboarding.demo.polish.slot4From"), to: t("onboarding.demo.polish.slot4To"), slot: 4 },
  ];
  const tail = t("onboarding.demo.polish.text4");
  if (tail) parts.push(tail);
  return parts;
}

function stepsOf(t: TranslateFn, kind: FeatureDemoKind, keyLabel: string, hold: boolean): [string, string, string] {
  const press = t(hold ? "onboarding.demo.pressHold" : "onboarding.demo.pressTap", { key: keyLabel });
  const end = t(hold ? "onboarding.demo.endHold" : "onboarding.demo.endTap");
  switch (kind) {
    case "dictate":
      return [press, t("onboarding.demo.step.speak", { end }), t("onboarding.demo.step.textAppears")];
    case "translate":
      return [press, t("onboarding.demo.step.speak", { end }), t("onboarding.demo.step.translationAppears")];
    case "edit":
      return [
        t("onboarding.demo.step.selectAndPress", { press }),
        t("onboarding.demo.step.speakEdit", { end }),
        t("onboarding.demo.step.textReplaced"),
      ];
    case "ask":
      return [press, t("onboarding.demo.step.speakQuestion", { end }), t("onboarding.demo.step.answerFloats")];
    case "polish":
      return [
        t("onboarding.demo.step.polishRaw"),
        t("onboarding.demo.step.polishAction"),
        t("onboarding.demo.step.polishClean"),
      ];
    case "orb":
      return [
        t("onboarding.demo.step.clickOrb"),
        t("onboarding.demo.step.speakClickAgain"),
        t("onboarding.demo.step.textAppears"),
      ];
    case "shake":
      return [
        t("onboarding.demo.step.shakeClickOrb"),
        t("onboarding.demo.step.speakClickAgain"),
        t("onboarding.demo.step.textAppears"),
      ];
    case "shakeDirect":
      return [
        t("onboarding.demo.step.shakeMouse"),
        t("onboarding.demo.step.speakOnly"),
        t("onboarding.demo.step.textAppears"),
      ];
  }
}

function liveStepsOf(t: TranslateFn, kind: FeatureDemoKind, keyLabel: string, hold: boolean): [string, string, string] {
  if (kind === "polish") {
    const press = t(hold ? "onboarding.demo.pressHold" : "onboarding.demo.pressTap", { key: keyLabel });
    const end = t(hold ? "onboarding.demo.endHold" : "onboarding.demo.endTap");
    return [press, t("onboarding.demo.liveStep.polishSpeak", { end }), t("onboarding.demo.liveStep.polishResult")];
  }
  return stepsOf(t, kind, keyLabel, hold);
}

function livePlaceholderOf(t: TranslateFn, kind: FeatureDemoKind, keyLabel: string, hold: boolean): string {
  const press = t(hold ? "onboarding.demo.pressHold" : "onboarding.demo.pressTap", { key: keyLabel });
  switch (kind) {
    case "polish":
      return t("onboarding.demo.livePlaceholder.polish", { press });
    case "orb":
      return t("onboarding.demo.livePlaceholder.orb");
    case "shake":
      return t("onboarding.demo.livePlaceholder.shake");
    case "shakeDirect":
      return t("onboarding.demo.livePlaceholder.shakeDirect");
    default:
      return t("onboarding.demo.livePlaceholder.default", { press });
  }
}

interface MissingTryPermissions {
  accessibility: boolean;
  microphone: boolean;
}

async function checkTryPermissions(): Promise<MissingTryPermissions> {
  if (isMacOS) {
    try {
      const status = await cmd<SetupStatus>(CMD.getSetupStatus);
      if (status && Array.isArray(status.checks)) {
        setQueryData(setupStatusQuery, status);
        return {
          accessibility: status.checks.some((item) => item.id === "permissions" && item.status === "blocked"),
          microphone: status.checks.some(
            (item) => item.id === "microphone" && item.status === "blocked" && item.action === "privacy:microphone",
          ),
        };
      }
    } catch {
      // 查询失败时不阻断基础交互，由后续听写链路继续报错。
    }
    return { accessibility: false, microphone: false };
  }
  try {
    const denied = await cmd<boolean>(CMD.microphonePermissionDenied);
    return { accessibility: false, microphone: denied === true };
  } catch {
    return { accessibility: false, microphone: false };
  }
}

/**
 * 功能示意：用一小段循环动画说明「怎么触发 → 说什么 → 结果出现在哪」。
 * 系统要求减少动态效果时停在代表帧；开启 interactive 时可点击气泡原地试说，步骤条实时跟随。
 */
export function FeatureDemo({
  kind,
  keyLabel,
  hold = false,
  interactive = false,
  phase = "idle",
  liveText = "",
  className,
}: {
  kind: FeatureDemoKind;
  keyLabel?: string;
  hold?: boolean;
  interactive?: boolean;
  phase?: DictationPhase;
  liveText?: string;
  className?: string;
}) {
  const t = useT();
  const resolvedKeyLabel = keyLabel ?? t("onboarding.demo.defaultKey");
  const [trying, setTrying] = useState(false);
  const [tryText, setTryText] = useState("");
  const [missingPerm, setMissingPerm] = useState<MissingTryPermissions | null>(null);
  const [permBusy, setPermBusy] = useState<"accessibility" | "microphone" | null>(null);
  const [permError, setPermError] = useState("");
  const [liveError, setLiveError] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const mountedRef = useRef(true);
  // 每次切换示意、关闭权限弹窗或重新点击试说都递增，用于丢弃在途过期异步结果。
  const permCheckSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      permCheckSeqRef.current += 1;
    };
  }, []);

  useEffect(() => {
    permCheckSeqRef.current += 1;
    setTrying(false);
    setTryText("");
    setMissingPerm(null);
    setPermError("");
    setLiveError("");
  }, [kind]);

  // 仅消费本次试说期间新产生的听写错误，避免把进入试说前的历史错误带入空白输入框。
  useEffect(() => {
    if (!trying) {
      setLiveError("");
      return;
    }
    setLiveError("");
    return useDictationStore.subscribe((next) => {
      setLiveError(next.statusTone === "err" ? next.statusText : "");
    });
  }, [trying]);

  useEffect(() => {
    if (!trying) return;
    const frame = window.requestAnimationFrame(() => inputRef.current?.focus());
    return () => window.cancelAnimationFrame(frame);
  }, [trying]);

  useEffect(() => {
    if (!interactive) return;
    void cmd(CMD.setDictationInlineDemo, { active: trying }).catch(() => undefined);
    return () => {
      if (trying) void cmd(CMD.setDictationInlineDemo, { active: false }).catch(() => undefined);
    };
  }, [interactive, trying]);

  const closePermModal = useCallback(() => {
    permCheckSeqRef.current += 1;
    setMissingPerm(null);
    setPermError("");
  }, []);

  const recheckPermissions = useCallback(async (expectedSeq?: number) => {
    const seq = expectedSeq ?? permCheckSeqRef.current;
    const missing = await checkTryPermissions();
    if (!mountedRef.current || permCheckSeqRef.current !== seq) return;
    if (!missing.accessibility && !missing.microphone) {
      setMissingPerm(null);
      setPermError("");
      setTrying(true);
    } else {
      setMissingPerm(missing);
    }
  }, []);

  const refreshMissingPermissions = useCallback(() => {
    void recheckPermissions();
  }, [recheckPermissions]);

  useMacPermissionAutoRefresh(Boolean(missingPerm), refreshMissingPermissions, Boolean(missingPerm));

  useEffect(() => {
    if (!missingPerm || isMacOS) return;
    window.addEventListener("focus", refreshMissingPermissions);
    return () => window.removeEventListener("focus", refreshMissingPermissions);
  }, [missingPerm, refreshMissingPermissions]);

  const isRecording = phase === "waitingForVoice" || phase === "recording";
  const isProcessing = phase === "finishing" || phase === "processingFile" || phase === "injecting";
  const isDictating = isRecording || isProcessing;

  const enterTry = () => {
    if (!interactive) return;
    const seq = ++permCheckSeqRef.current;
    setPermError("");
    void checkTryPermissions().then((missing) => {
      if (!mountedRef.current || permCheckSeqRef.current !== seq) return;
      if (missing.accessibility || missing.microphone) {
        setMissingPerm(missing);
        return;
      }
      setTrying(true);
    });
  };
  const exitTry = () => {
    permCheckSeqRef.current += 1;
    setTrying(false);
    setTryText("");
  };

  const grantAccessibility = async () => {
    const seq = permCheckSeqRef.current;
    setPermBusy("accessibility");
    setPermError("");
    try {
      await cmd(CMD.requestSetupPermissions);
      await recheckPermissions(seq);
    } catch (reason) {
      if (mountedRef.current && permCheckSeqRef.current === seq) {
        setPermError(String(reason));
      }
    } finally {
      if (mountedRef.current) setPermBusy(null);
    }
  };

  const openMicSettings = async () => {
    const seq = permCheckSeqRef.current;
    setPermBusy("microphone");
    setPermError("");
    try {
      await cmd(CMD.openPrivacySettings, { kind: "microphone" });
    } catch (reason) {
      if (mountedRef.current && permCheckSeqRef.current === seq) {
        setPermError(String(reason));
      }
    } finally {
      if (mountedRef.current) setPermBusy(null);
    }
  };

  const steps = trying
    ? liveStepsOf(t, kind, resolvedKeyLabel, hold)
    : stepsOf(t, kind, resolvedKeyLabel, hold);
  const hasText = tryText.trim().length > 0;
  const liveStep: 1 | 2 | 3 = isDictating ? 2 : hasText ? 3 : 1;

  return (
    <div
      role={interactive ? "region" : "img"}
      aria-label={steps.join(t("onboarding.demo.stepSeparator"))}
      className={cn(
        "fd",
        `fd-${kind === "orb" ? "orb-click" : kind}`,
        hold && "fd-hold",
        trying && "fd-trying",
        className,
      )}
    >
      <div className="fd-scene" aria-hidden={!interactive}>
        {trying ? (
          <LiveScene
            kind={kind}
            keyLabel={resolvedKeyLabel}
            inputRef={inputRef}
            value={tryText}
            onChange={setTryText}
            placeholder={livePlaceholderOf(t, kind, resolvedKeyLabel, hold)}
            hasText={hasText}
            isRecording={isRecording}
            isProcessing={isProcessing}
            liveText={liveText}
            onBlur={() => {
              if (!isDictating) exitTry();
            }}
            onEscape={exitTry}
          />
        ) : (
          <Scene kind={kind} keyLabel={resolvedKeyLabel} interactive={interactive} onTry={enterTry} />
        )}
      </div>
      {liveError && (
        <p role="alert" className="mt-2 max-w-[360px] text-center text-xs leading-relaxed text-[var(--color-err)]">
          {liveError}
        </p>
      )}
      <div className="fd-steps" aria-hidden={!trying}>
        {steps.map((step, index) => {
          const stepNum = index + 1;
          const active = trying && liveStep === stepNum;
          const done = trying && liveStep > stepNum;
          return (
            <span
              key={index}
              className={cn(`fd-s${stepNum}`, active && "is-active", done && "is-done")}
            >
              <b>{done ? "✓" : stepNum}</b>
              {step}
            </span>
          );
        })}
      </div>

      <Modal
        open={Boolean(missingPerm)}
        onClose={closePermModal}
        title={t("onboarding.demo.permModal.title")}
        className="max-w-[440px]"
        footer={
          <Button size="sm" variant="ghost" onClick={closePermModal}>
            {t("common.action.close")}
          </Button>
        }
      >
        <div className="space-y-3">
          <p className="text-[13px] leading-relaxed text-[var(--color-fg-muted)]">
            {t("onboarding.demo.permModal.desc")}
          </p>
          {missingPerm?.accessibility && (
            <PermissionCallout
              tone="warn"
              title={t("onboarding.permission.accessibility.title")}
              description={t("onboarding.demo.permModal.accessibilityDesc")}
              actionLabel={
                permBusy === "accessibility"
                  ? t("onboarding.permission.requesting")
                  : t("onboarding.permission.grant")
              }
              actionVariant="primary"
              disabled={permBusy !== null}
              onAction={() => void grantAccessibility()}
              className="border-0"
            />
          )}
          {missingPerm?.microphone && (
            <PermissionCallout
              tone="error"
              title={t("onboarding.permission.mic.title")}
              description={t("onboarding.demo.permModal.microphoneDesc")}
              actionLabel={t("onboarding.permission.openSettings")}
              actionVariant="primary"
              disabled={permBusy !== null}
              onAction={() => void openMicSettings()}
              className="border-0"
            />
          )}
          {permError && (
            <p role="alert" className="text-xs text-[var(--color-err)]">{permError}</p>
          )}
        </div>
      </Modal>
    </div>
  );
}

function Scene({
  kind,
  keyLabel,
  interactive,
  onTry,
}: {
  kind: FeatureDemoKind;
  keyLabel: string;
  interactive: boolean;
  onTry: () => void;
}) {
  const t = useT();
  const dictateText = t("onboarding.demo.scene.dictateText");
  switch (kind) {
    case "dictate":
      return <>
        <InputBox interactive={interactive} onTry={onTry}><Output text={dictateText} /></InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say={dictateText} />
      </>;
    case "translate":
      return <>
        <InputBox><Output text={t("onboarding.demo.scene.translateOut")} /></InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say={t("onboarding.demo.scene.translateSay")} />
      </>;
    case "edit":
      return <>
        <InputBox>
          <span className="fd-sel">
            <span className="fd-sel-old"><span className="fd-sel-bg" /><span>{t("onboarding.demo.scene.editOld")}</span></span>
            <span className="fd-sel-new">{t("onboarding.demo.scene.editNew")}</span>
          </span>
        </InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say={t("onboarding.demo.scene.editSay")} />
      </>;
    case "ask":
      return <>
        <div className="fd-doc">
          <div className="fd-ph" style={{ width: 150 }} />
          <div className="fd-ph" style={{ width: 170, marginLeft: 16 }} />
          <div className="fd-ph" style={{ width: 90, marginLeft: 16 }} />
        </div>
        <div className="fd-ans"><div className="fd-ans-label">{t("onboarding.demo.scene.askLabel")}</div><div className="fd-txt"><Chars text={t("onboarding.demo.scene.askAnswer")} span={ANSWER_SPAN} /></div></div>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say={t("onboarding.demo.scene.askSay")} />
      </>;
    case "polish":
      return <>
        <div
          className={cn("fd-para", interactive && "is-interactive")}
          onClick={interactive ? onTry : undefined}
        >
          {interactive && <TryBubble onClick={onTry} />}
          <div className="fd-para-inner">
            {polishPartsOf(t).map((part, index) => typeof part === "string"
              ? <span key={index}>{part}</span>
              : <span key={index}>
                <span className={`fd-old fd-e${part.slot}`} style={widthOf(part.from)}>{part.from}</span>
                {part.to && <span className={`fd-new fd-e${part.slot}`} style={widthOf(part.to)}>{part.to}</span>}
              </span>)}
          </div>
        </div>
      </>;
    case "orb":
      return <>
        <InputBox top={LOW_INPUT_TOP} interactive={interactive} onTry={onTry}><Output text={dictateText} /></InputBox>
        <Orb x={230} y={60} />
        <div className="fd-rp fd-rp-start" style={{ left: 250, top: 80 }} />
        <div className="fd-rp fd-rp-stop" style={{ left: 250, top: 80 }} />
        <Cursor x={250} y={80} />
      </>;
    case "shake":
      return <>
        <InputBox top={LOW_INPUT_TOP} interactive={interactive} onTry={onTry}><Output text={dictateText} /></InputBox>
        <Orb x={230} y={60} />
        <div className="fd-rp fd-rp-start" style={{ left: 250, top: 80 }} />
        <div className="fd-rp fd-rp-stop" style={{ left: 250, top: 80 }} />
        <Cursor x={250} y={80} className="fd-shake-cur" />
      </>;
    case "shakeDirect":
      return <>
        <InputBox interactive={interactive} onTry={onTry}><Output text={dictateText} /></InputBox>
        <Cursor x={340} y={96} className="fd-shake-cur" />
        <Capsule say={dictateText} />
      </>;
  }
}

function TryBubble({ onClick }: { onClick: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      className="fd-try-bubble"
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
    >
      {t("onboarding.demo.tryBubble")}
    </button>
  );
}

function LiveScene({
  kind,
  keyLabel,
  inputRef,
  value,
  onChange,
  placeholder,
  hasText,
  isRecording,
  isProcessing,
  liveText,
  onBlur,
  onEscape,
}: {
  kind: FeatureDemoKind;
  keyLabel: string;
  inputRef: React.RefObject<HTMLInputElement | null>;
  value: string;
  onChange: (value: string) => void;
  placeholder: string;
  hasText: boolean;
  isRecording: boolean;
  isProcessing: boolean;
  liveText: string;
  onBlur: () => void;
  onEscape: () => void;
}) {
  const t = useT();
  const inputEl = (
    <input
      ref={inputRef}
      type="text"
      aria-label={t("onboarding.demo.liveInputAria")}
      value={value}
      onChange={(event) => onChange(event.target.value)}
      onBlur={onBlur}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          onEscape();
        }
      }}
      placeholder={placeholder}
      className="fd-live-input"
    />
  );

  const showKey = kind === "dictate" || kind === "polish";
  const showBubble = (kind === "dictate" || kind === "shakeDirect") && Boolean(liveText.trim()) && (isRecording || isProcessing);
  const top = kind === "orb" || kind === "shake" ? LOW_INPUT_TOP : undefined;

  return (
    <>
      {kind === "polish" ? (
        <div className="fd-para is-live">{inputEl}</div>
      ) : (
        <div className="fd-input is-live" style={{ top }}>
          {inputEl}
          <span className={cn("fd-send is-live", hasText && "is-ready")} aria-hidden>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="M12 19V5" /><path d="m6 11 6-6 6 6" /></svg>
          </span>
        </div>
      )}

      {showKey && (
        <div
          className={cn(
            "fd-key is-live",
            isRecording && "is-pressed",
            !isRecording && !isProcessing && !hasText && "is-prompt",
          )}
          aria-hidden
        >
          {keyLabel}
        </div>
      )}

      {showBubble && (
        <div className="fd-bub is-live" aria-hidden>
          <div>{liveText}</div>
        </div>
      )}

      <div className="fd-capbox" aria-hidden>
        <div className={cn("fd-cap is-live", isRecording && "is-recording", isProcessing && "is-processing")}>
          <LiveWaveform active={isRecording} />
          <div className="fd-dots is-live">
            {Array.from({ length: 7 }, (_, index) => <i key={index} />)}
          </div>
        </div>
      </div>
    </>
  );
}

/** 与原生听写胶囊（overlay-core/src/indicator.rs）同源的实时滚动声波参数。 */
const LIVE_WAVE_BARS = 14;
const LIVE_WAVE_SLOTS = LIVE_WAVE_BARS + 1;
const LIVE_WAVE_STEP_PX = 6;
const LIVE_WAVE_BAR_S = 0.16;
const LIVE_WAVE_FULL_RMS = 0.25;
const LIVE_WAVE_NEIGHBOR_SMOOTH = 0.35;
const LIVE_WAVE_SILENT = 0.03;
const LIVE_WAVE_MIN_H = 2;
const LIVE_WAVE_MAX_H = 22;
const LIVE_WAVE_FADE_BARS = 5;

function liveWaveBarLevel(rms: number) {
  if (!Number.isFinite(rms)) return 0;
  const normalized = Math.max(0, Math.min(1, rms / LIVE_WAVE_FULL_RMS));
  return Math.pow(normalized, 0.8);
}

function LiveWaveform({ active }: { active: boolean }) {
  const stripRef = useRef<HTMLDivElement>(null);
  const barRefs = useRef<Array<HTMLElement | null>>([]);
  const waveRef = useRef({
    bars: new Array<number>(LIVE_WAVE_SLOTS).fill(0),
    accSum: 0,
    accCount: 0,
    scroll: 0,
  });

  useTauriEvent<{ active?: boolean; level?: number; peaks?: number[] }>(
    EVT.indicatorWaveform,
    (payload) => {
      if (!payload?.active) return;
      const peaks = Array.isArray(payload.peaks) ? payload.peaks : [];
      const rms = peaks.length > 0
        ? peaks.reduce((sum, value) => sum + (Number(value) || 0), 0) / peaks.length
        : Number(payload.level) || 0;
      const state = waveRef.current;
      state.accSum += liveWaveBarLevel(rms);
      state.accCount += 1;
    },
    active,
    "main",
  );

  useEffect(() => {
    const state = waveRef.current;
    state.bars.fill(0);
    state.accSum = 0;
    state.accCount = 0;
    state.scroll = 0;

    const paint = () => {
      const strip = stripRef.current;
      if (strip) {
        strip.style.transform = `translate3d(${-state.scroll * LIVE_WAVE_STEP_PX}px, 0, 0)`;
      }
      for (let i = 0; i < LIVE_WAVE_SLOTS; i += 1) {
        const el = barRefs.current[i];
        if (!el) continue;
        const level = state.bars[i] ?? 0;
        const height = Math.max(LIVE_WAVE_MIN_H, LIVE_WAVE_MIN_H + level * (LIVE_WAVE_MAX_H - LIVE_WAVE_MIN_H));
        const pos = i - state.scroll + 1;
        const fade = Math.max(0, Math.min(1, pos / LIVE_WAVE_FADE_BARS));
        el.style.height = `${height.toFixed(1)}px`;
        el.style.opacity = `${(0.35 + 0.65 * fade).toFixed(2)}`;
      }
    };

    paint();
    if (!active) return;

    let raf = 0;
    let last = performance.now();
    const tick = (now: number) => {
      const dt = Math.min(0.1, Math.max(0, (now - last) / 1000));
      last = now;
      state.scroll += dt / LIVE_WAVE_BAR_S;
      if (state.scroll >= 1) {
        if (state.accCount === 0) {
          state.scroll = 1;
        } else {
          const target = state.accSum / state.accCount;
          state.accSum = 0;
          state.accCount = 0;
          const previous = state.bars[state.bars.length - 1] ?? 0;
          const next = previous * LIVE_WAVE_NEIGHBOR_SMOOTH + target * (1 - LIVE_WAVE_NEIGHBOR_SMOOTH);
          if (next < LIVE_WAVE_SILENT && state.bars.every((bar) => bar < LIVE_WAVE_SILENT)) {
            state.scroll = 1;
          } else {
            state.bars.shift();
            state.bars.push(next);
            state.scroll = Math.min(0.999, state.scroll - 1);
          }
        }
      }
      paint();
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, [active]);

  return (
    <div className="fd-wave is-live">
      <div className="fd-wave-clip">
        <div ref={stripRef} className="fd-wave-strip">
          {Array.from({ length: LIVE_WAVE_SLOTS }, (_, index) => (
            <i
              key={index}
              ref={(node) => {
                barRefs.current[index] = node;
              }}
            />
          ))}
        </div>
      </div>
    </div>
  );
}

/** 单行输入框，右侧是发送按钮；有文字时按钮亮起。 */
function InputBox({
  top,
  interactive = false,
  onTry,
  children,
}: {
  top?: number;
  interactive?: boolean;
  onTry?: () => void;
  children: React.ReactNode;
}) {
  return (
    <div
      className={cn("fd-input", interactive && "is-interactive")}
      style={{ top }}
      onClick={interactive ? onTry : undefined}
    >
      {interactive && onTry && <TryBubble onClick={onTry} />}
      <div className="fd-txt">{children}</div>
      <span className="fd-send">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="M12 19V5" /><path d="m6 11 6-6 6 6" /></svg>
      </span>
    </div>
  );
}

function Output({ text }: { text: string }) {
  return <><span className="fd-out">{text}</span><span className="fd-caret" /></>;
}

/** 宽度上限：收起或展开时，max-width 在 0 与它之间过渡。 */
function widthOf(text: string) {
  return { "--w": `${[...text].length}em` } as React.CSSProperties;
}

/** 逐字淡入：字一开始就排好，只是透明；第 i 个字在 span 时段里依次出现。 */
function Chars({ text, span: [from, to] }: { text: string; span: [number, number] }) {
  const chars = [...text];
  const step = (to - from) / chars.length;
  return <>{chars.map((char, index) => (
    <span key={index} className="fd-ch" style={{ animationDelay: `${((from + index * step) / 100) * LOOP_S}s` }}>{char}</span>
  ))}</>;
}

/** 听写胶囊与上方的实时文字，二者同一中轴。 */
function Capsule({ say }: { say: string }) {
  return <>
    <div className="fd-bub"><div><Chars text={say} span={SAY_SPAN} /></div></div>
    <div className="fd-capbox">
      <div className="fd-cap">
        <div className="fd-wave">{WAVE.map((height, index) => <i key={index} style={{ height, opacity: WAVE_FADE[index] ?? 1 }} />)}</div>
        <div className="fd-dots">{Array.from({ length: 7 }, (_, index) => <i key={index} />)}</div>
      </div>
    </div>
  </>;
}

function Orb({ x, y }: { x: number; y: number }) {
  return (
    <div className="fd-orb" style={{ left: x, top: y }}>
      <span className="fd-orb-mic"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">{MIC_PATH.map((d) => <path key={d} d={d} />)}</svg></span>
      <span className="fd-orb-wave">{ORB_WAVE.map((height, index) => <i key={index} style={{ height }} />)}</span>
    </div>
  );
}

function Cursor({ x, y, className }: { x: number; y: number; className?: string }) {
  return (
    <svg className={cn("fd-cur", className)} style={{ left: x, top: y }} viewBox="0 0 18 22">
      <path d="M1 1 L1 17 L5.5 13 L8.5 20 L11 19 L8 12.2 L14 12.2 Z" strokeWidth="1.2" strokeLinejoin="round" />
    </svg>
  );
}
