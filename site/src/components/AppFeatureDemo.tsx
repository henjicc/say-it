import type { CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { MicIcon, SendArrowIcon } from "@site/components/Icons";

const WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const WAVE_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];
const ORB_WAVE = [6, 12, 16, 10, 5];
const LOOP_S = 8;

function charEm(ch: string): string {
  if (ch === " ") return "0.32em";
  return ch.charCodeAt(0) < 128 ? "0.62em" : "1.04em";
}

function GrowingChars({ text, span: [from, to] }: { text: string; span: [number, number] }) {
  const chars = Array.from(text);
  const step = chars.length > 1 ? (to - from) / (chars.length - 1) : 0;
  return (
    <>
      {chars.map((ch, idx) => (
        <span
          key={idx}
          className="fd-ch-grow"
          style={
            {
              "--cw": charEm(ch),
              animationDelay: `${(((from + idx * step) / 100) * LOOP_S).toFixed(2)}s`,
            } as CSSProperties
          }
        >
          {ch}
        </span>
      ))}
    </>
  );
}

function AnswerChars({ text, span: [from, to] }: { text: string; span: [number, number] }) {
  const chars = Array.from(text);
  const step = chars.length > 1 ? (to - from) / (chars.length - 1) : 0;
  return (
    <>
      {chars.map((ch, idx) => (
        <span
          key={idx}
          className="fd-ch"
          style={{ animationDelay: `${(((from + idx * step) / 100) * LOOP_S).toFixed(2)}s` }}
        >
          {ch}
        </span>
      ))}
    </>
  );
}

function Capsule({ say }: { say: string }) {
  return (
    <>
      <div className="fd-bub">
        <div
          style={{
            background: "var(--si-overlay)",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow-pop)",
          }}
        >
          <GrowingChars text={say} span={[22, 46]} />
        </div>
      </div>
      <div className="fd-capbox">
        <div
          className="fd-cap"
          style={{
            background: "var(--si-overlay)",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow-pop)",
          }}
        >
          <div className="fd-wave">
            {WAVE.map((height, index) => (
              <i key={index} style={{ height, opacity: WAVE_FADE[index] ?? 1 }} />
            ))}
          </div>
          <div className="fd-dots">
            {Array.from({ length: 7 }, (_, index) => (
              <i key={index} />
            ))}
          </div>
        </div>
      </div>
    </>
  );
}

/**
 * 直接复刻主窗口 `ui/src/components/FeatureDemo.tsx` 的原生功能示意动画（shake / edit / ask），
 * 仅展示单一核心动作，气泡随识别文字实时自适应宽度。
 */
export function AppFeatureDemo({
  kind,
  messages,
  localeKey,
}: {
  kind: "shake" | "edit" | "ask";
  messages: SiteMessages;
  localeKey: string;
}) {
  const demo = messages.featureDemos;

  return (
    <div key={localeKey} className={`fd fd-${kind} w-full max-w-[440px]`}>
      <div className="fd-scene" style={{ top: 6 }} aria-hidden="true">
        {kind === "shake" && (
          <>
            <div className="fd-input" style={{ top: 54, boxShadow: "var(--si-shadow)" }}>
              <div className="fd-txt">
                <span className="fd-out">{demo.shakeOutput}</span>
                <span className="fd-caret" />
              </div>
              <span className="fd-send">
                <SendArrowIcon className="h-3.5 w-3.5" />
              </span>
            </div>

            <div className="fd-orb" style={{ left: 230, top: 56 }}>
              <span className="fd-orb-mic">
                <MicIcon className="h-4 w-4" />
              </span>
              <span className="fd-orb-wave">
                {ORB_WAVE.map((height, index) => (
                  <i key={index} style={{ height }} />
                ))}
              </span>
            </div>

            <div className="fd-rp fd-rp-start" style={{ left: 250, top: 76 }} />
            <div className="fd-rp fd-rp-stop" style={{ left: 250, top: 76 }} />

            <svg className="fd-cur fd-shake-cur" style={{ left: 250, top: 76 }} viewBox="0 0 18 22">
              <path
                d="M1 1 L1 17 L5.5 13 L8.5 20 L11 19 L8 12.2 L14 12.2 Z"
                strokeWidth="1.2"
                strokeLinejoin="round"
              />
            </svg>
          </>
        )}

        {kind === "edit" && (
          <>
            <div className="fd-input" style={{ top: 14, boxShadow: "var(--si-shadow)" }}>
              <div className="fd-txt">
                <span className="fd-sel">
                  <span className="fd-sel-old">
                    <span className="fd-sel-bg" />
                    <span>{demo.editOld}</span>
                  </span>
                  <span className="fd-sel-new">{demo.editNew}</span>
                </span>
              </div>
              <span className="fd-send">
                <SendArrowIcon className="h-3.5 w-3.5" />
              </span>
            </div>
            <div className="fd-key si-mono">{demo.keyLabel}</div>
            <Capsule say={demo.editSay} />
          </>
        )}

        {kind === "ask" && (
          <>
            <div className="fd-doc" style={{ boxShadow: "var(--si-shadow)" }}>
              <div className="fd-ph" style={{ width: 150 }} />
              <div className="fd-ph" style={{ width: 170, marginLeft: 16 }} />
              <div className="fd-ph" style={{ width: 90, marginLeft: 16 }} />
            </div>
            <div className="fd-ans" style={{ boxShadow: "var(--si-shadow-pop)" }}>
              <div className="fd-ans-label">{demo.askLabel}</div>
              <div className="fd-txt">
                <AnswerChars text={demo.askAnswer} span={[68, 82]} />
              </div>
            </div>
            <div className="fd-key si-mono">{demo.keyLabel}</div>
            <Capsule say={demo.askSay} />
          </>
        )}
      </div>
    </div>
  );
}
