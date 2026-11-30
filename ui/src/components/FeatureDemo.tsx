import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { useTauriEvent } from "@/hooks/useTauriEvent";
import { CMD, EVT, cmd } from "@/lib/tauri";
import type { DictationPhase } from "@/store/useDictationStore";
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

const POLISH: Edit[] = [
  { from: "嗯那个，", slot: 1 },
  "我们明天下午",
  { from: "呃大概", slot: 2 },
  "三点",
  { from: "左右开个会吧", to: "开会", slot: 3 },
  "，你看",
  { from: "行不行啊", to: "可以吗？", slot: 4 },
];

function stepsOf(kind: FeatureDemoKind, keyLabel: string, hold: boolean): [string, string, string] {
  const press = `${hold ? "按住" : "按一下"} ${keyLabel}`;
  const end = hold ? "松开结束" : "再按一下结束";
  switch (kind) {
    case "dictate": return [press, `说话，${end}`, "文字出现在输入框"];
    case "translate": return [press, `说话，${end}`, "译文出现在输入框"];
    case "edit": return [`选中文字，${press}`, `说出修改要求，${end}`, "原文被替换"];
    case "ask": return [press, `说出问题，${end}`, "回答浮在旁边"];
    case "polish": return ["口语原话", "删掉口头语、改写措辞", "整理好的文字"];
    case "orb": return ["点悬浮球", "说话，再点一下", "文字出现在输入框"];
    case "shake": return ["晃动鼠标，点出现的悬浮球", "说话，再点一下", "文字出现在输入框"];
    case "shakeDirect": return ["晃动鼠标", "说话", "文字出现在输入框"];
  }
}

function liveStepsOf(kind: FeatureDemoKind, keyLabel: string, hold: boolean): [string, string, string] {
  if (kind === "polish") {
    const press = `${hold ? "按住" : "按一下"} ${keyLabel}`;
    const end = hold ? "松开结束" : "再按一下结束";
    return [press, `随口说一句，${end}`, "润色后的文字出现在框内"];
  }
  return stepsOf(kind, keyLabel, hold);
}

function livePlaceholderOf(kind: FeatureDemoKind, keyLabel: string, hold: boolean): string {
  const press = `${hold ? "按住" : "按一下"} ${keyLabel}`;
  switch (kind) {
    case "polish":
      return `${press}，带口头语随口说一句试试润色…`;
    case "orb":
      return "点桌面悬浮球开始说话…";
    case "shake":
      return "晃动鼠标唤出悬浮球，点击开始说话…";
    case "shakeDirect":
      return "快速左右晃动鼠标直接开始说话…";
    default:
      return `${press}，直接开始说话…`;
  }
}

/**
 * 功能示意：用一小段循环动画说明「怎么触发 → 说什么 → 结果出现在哪」。
 * 系统要求减少动态效果时停在代表帧；开启 interactive 时可点击气泡原地试说，步骤条实时跟随。
 */
export function FeatureDemo({
  kind,
  keyLabel = "快捷键",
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
  const [trying, setTrying] = useState(false);
  const [tryText, setTryText] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setTrying(false);
    setTryText("");
  }, [kind]);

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

  const isRecording = phase === "waitingForVoice" || phase === "recording";
  const isProcessing = phase === "finishing" || phase === "processingFile" || phase === "injecting";
  const isDictating = isRecording || isProcessing;

  const enterTry = () => {
    if (!interactive) return;
    setTrying(true);
  };
  const exitTry = () => {
    setTrying(false);
    setTryText("");
  };

  const steps = trying ? liveStepsOf(kind, keyLabel, hold) : stepsOf(kind, keyLabel, hold);
  const hasText = tryText.trim().length > 0;
  const liveStep: 1 | 2 | 3 = isDictating ? 2 : hasText ? 3 : 1;

  return (
    <div
      role={interactive ? "region" : "img"}
      aria-label={steps.join("，")}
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
            keyLabel={keyLabel}
            inputRef={inputRef}
            value={tryText}
            onChange={setTryText}
            placeholder={livePlaceholderOf(kind, keyLabel, hold)}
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
          <Scene kind={kind} keyLabel={keyLabel} interactive={interactive} onTry={enterTry} />
        )}
      </div>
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
  switch (kind) {
    case "dictate":
      return <>
        <InputBox interactive={interactive} onTry={onTry}><Output text="下午三点开会，记得带周报" /></InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say="下午三点开会，记得带周报" />
      </>;
    case "translate":
      return <>
        <InputBox><Output text="I'll send you the proposal tomorrow afternoon." /></InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say="明天下午把方案发你" />
      </>;
    case "edit":
      return <>
        <InputBox>
          <span className="fd-sel">
            <span className="fd-sel-old"><span className="fd-sel-bg" /><span>这个方案我觉得还行吧，你看看</span></span>
            <span className="fd-sel-new">该方案整体可行，请您审阅。</span>
          </span>
        </InputBox>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say="改得正式一点" />
      </>;
    case "ask":
      return <>
        <div className="fd-doc">
          <div className="fd-ph" style={{ width: 150 }} />
          <div className="fd-ph" style={{ width: 170, marginLeft: 16 }} />
          <div className="fd-ph" style={{ width: 90, marginLeft: 16 }} />
        </div>
        <div className="fd-ans"><div className="fd-ans-label">回答</div><div className="fd-txt"><Chars text="按行读取配置，跳过空行。" span={ANSWER_SPAN} /></div></div>
        <div className="fd-key">{keyLabel}</div>
        <Capsule say="这段代码在做什么？" />
      </>;
    case "polish":
      return <>
        <div
          className={cn("fd-para", interactive && "is-interactive")}
          onClick={interactive ? onTry : undefined}
        >
          {interactive && <TryBubble onClick={onTry} />}
          <div className="fd-para-inner">
            {POLISH.map((part, index) => typeof part === "string"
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
        <InputBox top={LOW_INPUT_TOP} interactive={interactive} onTry={onTry}><Output text="下午三点开会，记得带周报" /></InputBox>
        <Orb x={230} y={60} />
        <div className="fd-rp fd-rp-start" style={{ left: 250, top: 80 }} />
        <div className="fd-rp fd-rp-stop" style={{ left: 250, top: 80 }} />
        <Cursor x={250} y={80} />
      </>;
    case "shake":
      return <>
        <InputBox top={LOW_INPUT_TOP} interactive={interactive} onTry={onTry}><Output text="下午三点开会，记得带周报" /></InputBox>
        <Orb x={230} y={60} />
        <div className="fd-rp fd-rp-start" style={{ left: 250, top: 80 }} />
        <div className="fd-rp fd-rp-stop" style={{ left: 250, top: 80 }} />
        <Cursor x={250} y={80} className="fd-shake-cur" />
      </>;
    case "shakeDirect":
      return <>
        <InputBox interactive={interactive} onTry={onTry}><Output text="下午三点开会，记得带周报" /></InputBox>
        <Cursor x={340} y={96} className="fd-shake-cur" />
        <Capsule say="下午三点开会，记得带周报" />
      </>;
  }
}

function TryBubble({ onClick }: { onClick: () => void }) {
  return (
    <button
      type="button"
      className="fd-try-bubble"
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
    >
      点这里试说一句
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
  const inputEl = (
    <input
      ref={inputRef}
      type="text"
      aria-label="现场试说"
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
