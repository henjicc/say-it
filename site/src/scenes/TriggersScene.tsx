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

      {/* 右栏：上 5.5s 晃鼠唤球微电影 + 下双格「选区秒改 / 看屏问答」 */}
      <div key={localeKey} className="stagger-2 flex flex-col gap-3.5">
        {/* 上：晃鼠唤球 */}
        <div className="mini-stage m-shake h-[196px]" style={{ boxShadow: "var(--si-shadow)" }}>
          <span
            className="absolute left-3.5 top-3 z-10 rounded-[4px] border px-2 py-0.5 text-xs font-medium"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line)",
              color: "var(--si-fg-subtle)",
            }}
          >
            {triggers.orbTag}
          </span>

          <div className="fd-scene" style={{ top: 44, transform: "scale(1.06)" }} aria-hidden="true">
            <div className="fd-input" style={{ top: 28 }}>
              <div className="fd-txt">
                <span className="fd-out">{triggers.orbResult}</span>
                <span className="fd-caret" />
              </div>
              <div className="fd-send">
                <SendArrowIcon />
              </div>
            </div>

            <div className="fd-orb" style={{ left: 222, top: 30 }}>
              <div className="fd-orb-mic">
                <MicIcon />
              </div>
              <div className="fd-orb-wave">
                {ORB_WAVE.map((h, i) => (
                  <i key={i} style={{ height: h }} />
                ))}
              </div>
            </div>

            <div className="fd-rp fd-rp-1" style={{ left: 244, top: 52 }} />
            <div className="fd-rp fd-rp-2" style={{ left: 244, top: 52 }} />

            <svg className="fd-cur" style={{ left: 244, top: 52 }} viewBox="0 0 18 22">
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

        {/* 下：左「选区秒改」+ 右「看屏问答」 */}
        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <div className="mini-stage m-edit flex h-[176px] flex-col justify-between p-4">
            <span
              className="w-fit rounded-[4px] border px-2 py-0.5 text-xs font-medium"
              style={{
                background: "var(--si-surface)",
                borderColor: "var(--si-line)",
                color: "var(--si-fg-subtle)",
              }}
            >
              {triggers.editTag}
            </span>

            <div
              className="rounded-[8px] border px-3 py-2.5 text-xs"
              style={{ background: "var(--si-surface)", borderColor: "var(--si-line-strong)" }}
            >
              <span className="fd-sel">
                <span className="fd-sel-old">
                  <span className="fd-sel-bg" />
                  <span>{triggers.editOld}</span>
                </span>
                <span className="fd-sel-new font-medium">{triggers.editNew}</span>
              </span>
            </div>

            <div className="edit-say flex items-center gap-2 text-xs" style={{ color: "var(--si-accent-text)" }}>
              <span className="h-1.5 w-1.5 rounded-full" style={{ background: "var(--si-accent)" }} />
              <span>“{triggers.editSay}”</span>
            </div>
          </div>

          <div className="mini-stage m-ask flex h-[176px] flex-col justify-between p-4">
            <div className="flex items-center justify-between">
              <span
                className="rounded-[4px] border px-2 py-0.5 text-xs font-medium"
                style={{
                  background: "var(--si-surface)",
                  borderColor: "var(--si-line)",
                  color: "var(--si-fg-subtle)",
                }}
              >
                {triggers.askTag}
              </span>
              <span className="ask-q text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                “{triggers.askSay}”
              </span>
            </div>

            <div className="flex items-end gap-2.5">
              {/* 抽象代码文档骨架 */}
              <div
                className="flex h-20 w-24 flex-none flex-col justify-center gap-2 rounded-[6px] border p-2.5"
                style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
                aria-hidden="true"
              >
                <div className="h-1.5 w-14 rounded-full" style={{ background: "var(--si-line-strong)" }} />
                <div className="ml-2 h-1.5 w-16 rounded-full" style={{ background: "var(--si-line-strong)" }} />
                <div className="ml-2 h-1.5 w-10 rounded-full" style={{ background: "var(--si-line)" }} />
              </div>

              {/* 原生回答浮窗 */}
              <div
                className="ask-pop flex-1 rounded-[8px] border p-2.5 text-xs"
                style={{
                  background: "var(--si-overlay)",
                  borderColor: "var(--si-accent-border)",
                  boxShadow: "var(--si-shadow-pop)",
                }}
              >
                <div className="font-medium" style={{ color: "var(--si-accent-text)" }}>
                  {triggers.askAnswerLabel}
                </div>
                <div className="mt-1 leading-snug" style={{ color: "var(--si-fg)" }}>
                  {triggers.askAnswer}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
