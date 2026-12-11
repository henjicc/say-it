import type { SiteMessages } from "@site/i18n/messages";
import { AnimatedChars } from "@site/components/AnimatedChars";
import { SendArrowIcon } from "@site/components/Icons";

const WAVE = [6, 10, 14, 8, 18, 12, 22, 16, 10, 20, 12, 8, 4];
const WAVE_FADE = [0.35, 0.48, 0.61, 0.74, 0.87];

function MiniCapsule({ say }: { say: string }) {
  return (
    <>
      <div className="fd-bub">
        <div>
          <AnimatedChars text={say} startPct={22} endPct={46} />
        </div>
      </div>
      <div className="fd-capbox">
        <div className="fd-cap">
          <div className="fd-wave">
            {WAVE.map((h, i) => (
              <i key={i} style={{ height: h, opacity: WAVE_FADE[i] ?? 1 }} />
            ))}
          </div>
          <div className="fd-dots">
            {Array.from({ length: 7 }, (_, i) => (
              <i key={i} />
            ))}
          </div>
        </div>
      </div>
    </>
  );
}

export function AssistantScene({
  messages,
  localeKey,
}: {
  messages: SiteMessages;
  localeKey: string;
}) {
  const { assistant } = messages;

  return (
    <>
      <div className="stagger-1 mb-8 text-center">
        <h2 className="text-3xl font-semibold tracking-tight sm:text-5xl">{assistant.title}</h2>
        <p className="mt-3 text-sm sm:text-base" style={{ color: "var(--si-fg-subtle)" }}>
          {assistant.subtitle}
        </p>
      </div>

      <div
        key={localeKey}
        className="stagger-2 grid w-full max-w-5xl grid-cols-1 gap-4 md:grid-cols-2"
      >
        {/* 左：选区改写 */}
        <div className="cinema-card m-dictate m-edit" style={{ height: 276 }}>
          <div
            className="absolute left-4 top-3.5 z-10 rounded-[4px] border px-2 py-0.5 text-xs font-medium"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line)",
              color: "var(--si-fg-subtle)",
            }}
          >
            {assistant.editTag}
          </div>
          <div className="fd-scene" style={{ top: 44, transform: "scale(0.95)" }} aria-hidden="true">
            <div className="fd-input">
              <div className="fd-txt">
                <span className="fd-sel">
                  <span className="fd-sel-old">
                    <span className="fd-sel-bg" />
                    <span>{assistant.editOld}</span>
                  </span>
                  <span className="fd-sel-new">{assistant.editNew}</span>
                </span>
              </div>
              <div className="fd-send">
                <SendArrowIcon />
              </div>
            </div>
            <div className="fd-key">Alt + E</div>
            <MiniCapsule say={assistant.editSay} />
          </div>
        </div>

        {/* 右：看屏问答 */}
        <div className="cinema-card m-dictate m-ask" style={{ height: 276 }}>
          <div
            className="absolute left-4 top-3.5 z-10 rounded-[4px] border px-2 py-0.5 text-xs font-medium"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line)",
              color: "var(--si-fg-subtle)",
            }}
          >
            {assistant.askTag}
          </div>
          <div className="fd-scene" style={{ top: 44, transform: "scale(0.95)" }} aria-hidden="true">
            <div
              className="absolute left-5 top-2 flex h-16 w-56 flex-col gap-2.5 rounded-[6px] border p-3"
              style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
            >
              <div className="h-1.5 w-32 rounded-full" style={{ background: "var(--si-line-strong)" }} />
              <div className="ml-3 h-1.5 w-40 rounded-full" style={{ background: "var(--si-line-strong)" }} />
              <div className="ml-3 h-1.5 w-24 rounded-full" style={{ background: "var(--si-line)" }} />
            </div>

            <div
              className="fd-ans absolute left-[228px] top-2 flex w-[192px] flex-col gap-1 rounded-[8px] border px-3 py-2.5"
              style={{
                background: "var(--si-overlay)",
                borderColor: "var(--si-line-strong)",
                boxShadow: "var(--si-shadow-pop)",
              }}
            >
              <div className="text-xs font-medium" style={{ color: "var(--si-accent-text)" }}>
                {assistant.askAnswerLabel}
              </div>
              <div className="text-xs leading-snug" style={{ color: "var(--si-fg)" }}>
                <AnimatedChars text={assistant.askAnswer} startPct={67} endPct={82} />
              </div>
            </div>

            <div className="fd-key">Alt + Q</div>
            <MiniCapsule say={assistant.askSay} />
          </div>
        </div>
      </div>
    </>
  );
}
