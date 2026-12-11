import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { MicIcon, SendArrowIcon } from "@site/components/Icons";

const WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const WAVE_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];
const ORB_WAVE = [6, 12, 16, 10, 5];
const INTERACTIVE_LOOP_MS = 5800;

function streamText(text: string, ms: number, startMs: number, durationMs: number): string {
  if (ms < startMs) return "";
  const chars = Array.from(text);
  const ratio = Math.min(1, (ms - startMs) / Math.max(1, durationMs));
  const count = Math.max(1, Math.ceil(ratio * chars.length));
  return chars.slice(0, count).join("");
}

/**
 * 复刻主界面 `FeatureDemo`（shake / edit / ask），
 * 桌面端按 1.24x 放大呈现，识别气泡与回答以自然快节奏流式出现、气泡真实自适应文本宽度。
 */
export function AppFeatureDemo({
  kind,
  messages,
  localeKey,
  active,
}: {
  kind: "shake" | "edit" | "ask";
  messages: SiteMessages;
  localeKey: string;
  active: boolean;
}) {
  const demo = messages.featureDemos;
  const [ms, setMs] = useState(0);

  useEffect(() => {
    if (!active || kind === "shake") return;
    let raf = 0;
    const start = performance.now();
    const tick = (now: number) => {
      setMs((now - start) % INTERACTIVE_LOOP_MS);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, [active, kind, localeKey]);

  if (kind === "shake") {
    return (
      <div key={localeKey} className="fd fd-lg fd-shake w-full max-w-[580px]">
        <div className="fd-scene" aria-hidden="true">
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
        </div>
      </div>
    );
  }

  // edit 与 ask 统一采用紧凑 brisk 5.8s 节奏：
  // 0.1–0.6s 选区/准备 → 0.55–0.8s 按键 → 0.85–1.65s 快速自然语速说完 → 1.75–2.55s 处理点阵 → 2.65–5.5s 出结果
  const isKeyDown = (ms >= 520 && ms < 740) || (ms >= 1900 && ms < 2120);
  const isRecording = ms >= 720 && ms < 2050;
  const isProcessing = ms >= 2050 && ms < 2750;
  const showCapsule = isRecording || isProcessing;
  const isResult = ms >= 2800 && ms < 5550;

  const sayText = kind === "edit" ? demo.editSay : demo.askSay;
  const sayDuration = Math.min(720, Math.max(420, Array.from(sayText).length * 70));
  const spoken = ms >= 880 && ms < 2700 ? streamText(sayText, ms, 880, sayDuration) : "";
  const showBubble = spoken.length > 0;

  const isSelected = ms >= 160 && ms < 2800;
  const answerText = isResult ? streamText(demo.askAnswer, ms, 2860, 680) : "";

  return (
    <div className="fd fd-lg w-full max-w-[580px]">
      <div className="fd-scene" aria-hidden="true">
        {kind === "edit" ? (
          <div className="fd-input" style={{ top: 14, boxShadow: "var(--si-shadow)" }}>
            <div className="fd-txt">
              <span className="fd-sel">
                <span
                  className="fd-sel-old"
                  style={{
                    opacity: isResult ? 0 : 1,
                    transition: "opacity 160ms var(--ease-out)",
                  }}
                >
                  <span
                    className="fd-sel-bg"
                    style={{
                      clipPath: isSelected ? "inset(0 0 0 0)" : "inset(0 100% 0 0)",
                      opacity: isResult ? 0 : 1,
                      transition: "clip-path 360ms var(--ease-out), opacity 140ms var(--ease-out)",
                    }}
                  />
                  <span>{demo.editOld}</span>
                </span>
                <span
                  className="fd-sel-new"
                  style={{
                    opacity: isResult ? 1 : 0,
                    transition: "opacity 180ms var(--ease-out)",
                  }}
                >
                  {demo.editNew}
                </span>
              </span>
            </div>
            <span
              className="fd-send"
              style={{
                background: isResult ? "var(--si-accent)" : "var(--si-surface-2)",
                color: isResult ? "#ffffff" : "var(--si-fg-faint)",
                transition: "background-color 180ms var(--ease-out), color 180ms var(--ease-out)",
              }}
            >
              <SendArrowIcon className="h-3.5 w-3.5" />
            </span>
          </div>
        ) : (
          <>
            <div className="fd-doc" style={{ boxShadow: "var(--si-shadow)" }}>
              <div className="fd-ph" style={{ width: 150 }} />
              <div className="fd-ph" style={{ width: 170, marginLeft: 16 }} />
              <div className="fd-ph" style={{ width: 90, marginLeft: 16 }} />
            </div>
            <div
              className="fd-ans"
              style={{
                boxShadow: "var(--si-shadow-pop)",
                opacity: isResult ? 1 : 0,
                transform: isResult ? "translateY(0)" : "translateY(8px)",
                transition: "opacity 220ms var(--ease-out), transform 260ms var(--ease-out)",
              }}
            >
              <div className="fd-ans-label">{demo.askLabel}</div>
              <div className="fd-txt">{answerText}</div>
            </div>
          </>
        )}

        {/* 左下快捷键键帽 */}
        <div
          className="fd-key si-mono"
          style={{
            transform: isKeyDown ? "translateY(2px)" : "translateY(0)",
            borderBottomWidth: isKeyDown ? 1 : 2.5,
            background: isKeyDown ? "var(--si-accent)" : "var(--si-surface)",
            borderColor: isKeyDown ? "var(--si-accent)" : "var(--si-line-strong)",
            color: isKeyDown ? "#ffffff" : "var(--si-fg)",
            boxShadow: "var(--si-shadow-pop)",
            transition:
              "transform 110ms var(--ease-out), background-color 140ms var(--ease-out), border-color 140ms var(--ease-out), color 140ms var(--ease-out)",
          }}
        >
          {demo.keyLabel}
        </div>

        {/* 自适应气泡 */}
        <div className="fd-bub">
          <div
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              opacity: showBubble ? 1 : 0,
              transform: showBubble ? "translateY(0)" : "translateY(8px)",
              transition: "opacity 180ms var(--ease-out), transform 220ms var(--ease-out)",
            }}
          >
            {spoken}
          </div>
        </div>

        {/* 悬浮胶囊 */}
        <div className="fd-capbox">
          <div
            className="fd-cap"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              width: isProcessing ? 84 : 96,
              opacity: showCapsule ? 1 : 0,
              transform: showCapsule ? "translateY(0)" : "translateY(8px)",
              transition:
                "opacity 180ms var(--ease-out), transform 220ms var(--ease-out), width 240ms var(--ease-out)",
            }}
          >
            <div
              className="fd-wave"
              style={{
                opacity: isRecording ? 1 : 0,
                transition: "opacity 140ms var(--ease-out)",
              }}
            >
              {WAVE.map((height, index) => (
                <i key={index} style={{ height, opacity: WAVE_FADE[index] ?? 1 }} />
              ))}
            </div>
            <div
              className="fd-dots"
              style={{
                opacity: isProcessing ? 1 : 0,
                transition: "opacity 140ms var(--ease-out)",
              }}
            >
              {Array.from({ length: 7 }, (_, index) => (
                <i key={index} />
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
