import type { SiteMessages } from "@site/i18n/messages";
import { SceneInfoColumn } from "@site/components/SceneInfoColumn";
import { MicIcon, SendArrowIcon } from "@site/components/Icons";

const ORB_WAVE = [6, 12, 16, 10, 5];

export function TriggersScene({
  messages,
  localeKey,
}: {
  messages: SiteMessages;
  localeKey: string;
}) {
  const { triggers } = messages;

  return (
    <div className="split-shell">
      <SceneInfoColumn
        eyebrow={triggers.eyebrow}
        title={triggers.title}
        subtitle={triggers.subtitle}
        points={triggers.points}
      />

      {/* 右栏：彻底无外层方框，三组真实浮层通透舒展悬浮 */}
      <div key={localeKey} className="stagger-2 open-stage flex flex-col gap-10">
        {/* 上：放大版晃鼠唤球（直接浮在页面背景上） */}
        <div className="mini-stage m-shake h-[180px]">
          <div
            className="fd-scene"
            style={{ top: 18, transform: "scale(1.24)" }}
            aria-hidden="true"
          >
            <div
              className="fd-input"
              style={{ top: 24, boxShadow: "var(--si-shadow)" }}
            >
              <div className="fd-txt">
                <span className="fd-out">{triggers.orbResult}</span>
                <span className="fd-caret" />
              </div>
              <div className="fd-send">
                <SendArrowIcon />
              </div>
            </div>

            <div className="fd-orb" style={{ left: 222, top: 26 }}>
              <div className="fd-orb-mic">
                <MicIcon />
              </div>
              <div className="fd-orb-wave">
                {ORB_WAVE.map((h, i) => (
                  <i key={i} style={{ height: h }} />
                ))}
              </div>
            </div>

            <div className="fd-rp fd-rp-1" style={{ left: 244, top: 48 }} />
            <div className="fd-rp fd-rp-2" style={{ left: 244, top: 48 }} />

            <svg className="fd-cur" style={{ left: 244, top: 48 }} viewBox="0 0 18 22">
              <path
                d="M1 1l14 10-6 1-3 6z"
                fill="var(--si-fg)"
                stroke="var(--si-bg)"
                strokeWidth="1.5"
                strokeLinejoin="round"
              />
            </svg>
          </div>
        </div>

        {/* 下：左「选区秒改浮层」+ 右「看屏问答浮层」，无嵌套大盒 */}
        <div className="grid grid-cols-1 gap-8 sm:grid-cols-2">
          <div className="m-edit flex flex-col justify-center gap-3.5">
            <div
              className="rounded-[10px] border px-4 py-4 text-sm"
              style={{
                background: "var(--si-surface)",
                borderColor: "var(--si-line-strong)",
                boxShadow: "var(--si-shadow)",
              }}
            >
              <span className="fd-sel">
                <span className="fd-sel-old">
                  <span className="fd-sel-bg" />
                  <span>{triggers.editOld}</span>
                </span>
                <span className="fd-sel-new font-medium">{triggers.editNew}</span>
              </span>
            </div>
            <div
              className="edit-say flex items-center gap-2 pl-1 text-xs sm:text-sm"
              style={{ color: "var(--si-accent-text)" }}
            >
              <span className="h-1.5 w-1.5 rounded-full" style={{ background: "var(--si-accent)" }} />
              <span>“{triggers.editSay}”</span>
            </div>
          </div>

          <div className="m-ask flex flex-col justify-center gap-3">
            <div className="flex items-center gap-3">
              <div
                className="flex h-20 w-24 flex-none flex-col justify-center gap-2.5 rounded-[8px] border p-3"
                style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
                aria-hidden="true"
              >
                <div className="h-1.5 w-14 rounded-full" style={{ background: "var(--si-line-strong)" }} />
                <div className="ml-2 h-1.5 w-16 rounded-full" style={{ background: "var(--si-line-strong)" }} />
                <div className="ml-2 h-1.5 w-10 rounded-full" style={{ background: "var(--si-line)" }} />
              </div>

              <div
                className="ask-pop flex-1 rounded-[10px] border p-3.5 text-xs sm:text-sm"
                style={{
                  background: "var(--si-overlay)",
                  borderColor: "var(--si-accent-border)",
                  boxShadow: "var(--si-shadow-pop)",
                }}
              >
                <div className="text-xs font-medium" style={{ color: "var(--si-accent-text)" }}>
                  {triggers.askAnswerLabel}
                </div>
                <div className="mt-1 leading-snug" style={{ color: "var(--si-fg)" }}>
                  {triggers.askAnswer}
                </div>
              </div>
            </div>
            <div className="ask-q pl-1 text-xs" style={{ color: "var(--si-fg-subtle)" }}>
              “{triggers.askSay}”
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
