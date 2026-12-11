import { useEffect, useState, type CSSProperties } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SendArrowIcon } from "@site/components/Icons";

const CAP_WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const CAP_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];
const LOOP_MS = 8200;

function widthEm(text: string): CSSProperties {
  let em = 0;
  for (const ch of text) {
    if (ch === " ") em += 0.34;
    else em += ch.charCodeAt(0) < 128 ? 0.62 : 1.05;
  }
  return { "--w": `${em.toFixed(2)}em` } as CSSProperties;
}

/**
 * 首屏 8.2s 自然语速一体化演示：
 * 0.35s 按下 CapsLock → 0.55–2.25s 实时流式分块吐字（气泡真实随字数变宽）
 * → 2.45–5.25s 逐处删口误与纠错（气泡自适应收紧）→ 5.45–7.8s 干净文稿落入输入框。
 */
export function HeroScene({
  messages,
  localeKey,
  active,
}: {
  messages: SiteMessages;
  localeKey: string;
  active: boolean;
}) {
  const demo = messages.heroDemo;
  const [ms, setMs] = useState(0);

  useEffect(() => {
    if (!active) return;
    let raf = 0;
    const start = performance.now();
    const tick = (now: number) => {
      setMs((now - start) % LOOP_MS);
      raf = window.requestAnimationFrame(tick);
    };
    raf = window.requestAnimationFrame(tick);
    return () => window.cancelAnimationFrame(raf);
  }, [active, localeKey]);

  const isKeyDown = ms >= 350 && ms < 2450;
  const isRecording = ms >= 480 && ms < 2450;
  const isPolishing = ms >= 2450 && ms < 5350;
  const showCapsule = isRecording || isPolishing;
  const isDone = ms >= 5450 && ms < 7900;

  // 按正常语速依次放出词块（~270ms 一段），气泡宽度完全由真实渲染文本撑开，不切字、不闪空框
  const chunkCount = demo.speakChunks.length;
  const visibleChunks =
    ms < 580
      ? 0
      : ms >= 2450
        ? chunkCount
        : Math.min(chunkCount, Math.floor((ms - 580) / 260) + 1);
  const spokenSoFar = demo.speakChunks.slice(0, visibleChunks).join("");
  const showBubble = (visibleChunks > 0 && ms < 5350);

  // 润色 4 个删改位点依次触发（每个位点先划红线 260ms 再收起并展开新词）
  const slotState = (slot: 1 | 2 | 3 | 4): "idle" | "strike" | "done" => {
    const starts = { 1: 2650, 2: 3180, 3: 3700, 4: 4320 };
    const t0 = starts[slot];
    if (ms < t0) return "idle";
    if (ms < t0 + 280) return "strike";
    return "done";
  };

  return (
    <div className="fd fd-lg w-full max-w-[580px]">
      <div className="fd-scene" aria-hidden="true">
        {/* 1. 与主界面同源的 400×42 输入框 */}
        <div
          className="fd-input"
          style={{
            top: 10,
            borderColor: isDone ? "var(--si-accent)" : "var(--si-line-strong)",
            boxShadow: "var(--si-shadow)",
            transition: "border-color 220ms var(--ease-out)",
          }}
        >
          <div className="fd-txt">
            <span
              className="font-medium"
              style={{
                color: "var(--si-fg)",
                opacity: isDone ? 1 : 0,
                transition: "opacity 160ms var(--ease-out)",
              }}
            >
              {isDone ? demo.finalText : ""}
            </span>
            <span className="fd-caret" />
          </div>
          <span
            className="fd-send"
            style={{
              background: isDone ? "var(--si-accent)" : "var(--si-surface-2)",
              color: isDone ? "#ffffff" : "var(--si-fg-faint)",
              transition: "background-color 180ms var(--ease-out), color 180ms var(--ease-out)",
            }}
          >
            <SendArrowIcon className="h-3.5 w-3.5" />
          </span>
        </div>

        {/* 2. 真实自适应内容宽度的识别 + 润色悬浮气泡 */}
        <div className="fd-bub" style={{ top: 68 }}>
          <div
            className="inline-flex items-center"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              opacity: showBubble ? 1 : 0,
              transform: showBubble ? "translateY(0)" : "translateY(8px)",
              transition: "opacity 220ms var(--ease-out), transform 260ms var(--ease-out)",
            }}
          >
            {!isPolishing ? (
              <span>{spokenSoFar}</span>
            ) : (
              demo.polishParts.map((part, idx) => {
                if (typeof part === "string") return <span key={idx}>{part}</span>;
                const st = slotState(part.slot);
                const collapsed = st === "done";
                const struck = st === "strike" || st === "done";
                const insStyle = part.to ? widthEm(part.to) : undefined;
                return (
                  <span key={idx} className="inline-flex items-center">
                    <span
                      className="hf-edit-del"
                      style={{
                        ...widthEm(part.from),
                        maxWidth: collapsed ? 0 : "var(--w)",
                        opacity: collapsed ? 0 : struck ? 0.52 : 1,
                        color: struck ? "var(--si-fg-faint)" : "var(--si-fg)",
                        textDecorationColor: struck ? "var(--si-rec)" : "transparent",
                      }}
                    >
                      {part.from}
                    </span>
                    {part.to && (
                      <span
                        className="hf-edit-ins"
                        style={{
                          ...insStyle,
                          maxWidth: collapsed ? "var(--w)" : 0,
                          opacity: collapsed ? 1 : 0,
                          color: ms < 5100 ? "var(--si-accent-text)" : "var(--si-fg)",
                        }}
                      >
                        {part.to}
                      </span>
                    )}
                  </span>
                );
              })
            )}
          </div>
        </div>

        {/* 3. 左下快捷键键帽 */}
        <div
          className="fd-key si-mono"
          style={{
            top: 118,
            transform: isKeyDown ? "translateY(2px)" : "translateY(0)",
            borderBottomWidth: isKeyDown ? 1 : 2.5,
            background: isKeyDown ? "var(--si-accent)" : "var(--si-surface)",
            borderColor: isKeyDown ? "var(--si-accent)" : "var(--si-line-strong)",
            color: isKeyDown ? "#ffffff" : "var(--si-fg)",
            boxShadow: "var(--si-shadow-pop)",
            transition:
              "transform 120ms var(--ease-out), background-color 140ms var(--ease-out), border-color 140ms var(--ease-out), color 140ms var(--ease-out)",
          }}
        >
          {demo.keyLabel}
        </div>

        {/* 4. 中轴原生悬浮听写胶囊 */}
        <div className="fd-capbox" style={{ top: 115 }}>
          <div
            className="fd-cap"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              width: isPolishing ? 84 : 96,
              opacity: showCapsule ? 1 : 0,
              transform: showCapsule ? "translateY(0)" : "translateY(8px)",
              transition:
                "opacity 200ms var(--ease-out), transform 240ms var(--ease-out), width 260ms var(--ease-out)",
            }}
          >
            <div
              className="fd-wave"
              style={{
                opacity: isRecording ? 1 : 0,
                transition: "opacity 160ms var(--ease-out)",
              }}
            >
              {CAP_WAVE.map((h, i) => (
                <i key={i} style={{ height: h, opacity: CAP_FADE[i] ?? 1 }} />
              ))}
            </div>
            <div
              className="fd-dots"
              style={{
                opacity: isPolishing ? 1 : 0,
                transition: "opacity 160ms var(--ease-out)",
              }}
            >
              {Array.from({ length: 7 }, (_, i) => (
                <i key={i} />
              ))}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
