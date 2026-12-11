import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";
import { SceneInfoColumn } from "@site/components/SceneInfoColumn";

export function MoreScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const { more } = messages;
  const [imeCommitted, setImeCommitted] = useState(false);
  const [activeProfile, setActiveProfile] = useState(0);

  // 自动循环演示：输入法 Tab 续写 + 按软件听写方案自动流转
  useEffect(() => {
    if (!active) return;
    const imeTimer = window.setInterval(() => {
      setImeCommitted((prev) => !prev);
    }, 2400);
    const profTimer = window.setInterval(() => {
      setActiveProfile((prev) => (prev + 1) % more.profiles.length);
    }, 2800);
    return () => {
      window.clearInterval(imeTimer);
      window.clearInterval(profTimer);
    };
  }, [active, more.profiles.length]);

  return (
    <div className="split-shell">
      <SceneInfoColumn
        eyebrow={more.eyebrow}
        title={more.title}
        subtitle={more.subtitle}
        points={more.points}
      />

      {/* 右栏：上「说吧输入法原生候选条 & Tab 续写」+ 下「按前台软件自动切听写方案」 */}
      <div className="stagger-2 flex flex-col gap-3.5">
        {/* 上半：说吧输入法 */}
        <div className="stage-panel flex flex-col gap-3 p-5">
          <div className="flex items-center justify-between text-xs">
            <span className="font-medium" style={{ color: "var(--si-fg)" }}>
              {more.imeTitle}
            </span>
            <span
              className="rounded-[4px] border px-2 py-0.5 font-medium"
              style={{
                background: "var(--si-accent-soft)",
                borderColor: "var(--si-accent-border)",
                color: "var(--si-accent-text)",
              }}
            >
              {more.imeBadge}
            </span>
          </div>

          <div
            className="flex flex-wrap items-center gap-1.5 rounded-[8px] border px-3.5 py-3 text-sm"
            style={{ background: "var(--si-surface)", borderColor: "var(--si-line-strong)" }}
          >
            <span style={{ color: "var(--si-fg)" }}>{more.imePrefix}</span>
            {imeCommitted ? (
              <span className="font-medium" style={{ color: "var(--si-accent-text)" }}>
                {more.imeCommitted}
                <span className="fd-caret" />
              </span>
            ) : (
              <>
                <span
                  className="border-b-2 pb-0.5 font-medium"
                  style={{ borderColor: "var(--si-accent)", color: "var(--si-fg)" }}
                >
                  {more.imePinyin}
                </span>
                <span style={{ color: "var(--si-fg-faint)" }}>{more.imeGhost}</span>
                <span className="ime-tab-key si-mono ml-auto rounded-[4px] border px-2 py-0.5 text-xs">
                  Tab
                </span>
              </>
            )}
          </div>

          {/* 原生候选条 */}
          <div
            className="inline-flex w-fit flex-wrap items-center gap-1 rounded-[8px] border p-1.5 text-xs transition-opacity duration-200"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              opacity: imeCommitted ? 0.35 : 1,
            }}
          >
            <span
              className="rounded-[4px] px-2.5 py-1 font-medium"
              style={{ background: "var(--si-accent-soft)", color: "var(--si-accent-text)" }}
            >
              1. {more.imeCandidates[0]}
              <span className="ml-1.5 opacity-75">{more.imeHotwordTag}</span>
            </span>
            <span className="px-2.5 py-1" style={{ color: "var(--si-fg-muted)" }}>
              2. {more.imeCandidates[1]}
            </span>
            <span className="px-2.5 py-1" style={{ color: "var(--si-fg-muted)" }}>
              3. {more.imeCandidates[2]}
            </span>
          </div>
        </div>

        {/* 下半：按软件自动切听写方案 */}
        <div className="stage-panel flex flex-col gap-3 p-5">
          <div className="text-xs font-medium" style={{ color: "var(--si-fg-subtle)" }}>
            {more.profileTitle}
          </div>
          <div className="space-y-2">
            {more.profiles.map((profile, index) => {
              const isCurrent = index === activeProfile;
              return (
                <div
                  key={profile.app}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border px-3.5 py-2.5 text-xs transition-all duration-200"
                  style={{
                    background: isCurrent ? "var(--si-surface)" : "transparent",
                    borderColor: isCurrent ? "var(--si-accent)" : "var(--si-line)",
                    opacity: isCurrent ? 1 : 0.62,
                  }}
                >
                  <div className="flex items-center gap-2">
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{ background: isCurrent ? "var(--si-accent)" : "var(--si-fg-faint)" }}
                      aria-hidden="true"
                    />
                    <span className="font-semibold" style={{ color: "var(--si-fg)" }}>
                      {profile.app}
                    </span>
                    <span
                      className="rounded-[4px] px-1.5 py-0.5 font-medium"
                      style={{
                        background: isCurrent ? "var(--si-accent-soft)" : "var(--si-surface-2)",
                        color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-subtle)",
                      }}
                    >
                      {profile.mode}
                    </span>
                  </div>
                  <span style={{ color: "var(--si-fg-muted)" }}>{profile.rule}</span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
