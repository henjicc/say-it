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

  useEffect(() => {
    if (!active) return;
    const imeTimer = window.setInterval(() => {
      setImeCommitted((prev) => !prev);
    }, 2400);
    const profTimer = window.setInterval(() => {
      setActiveProfile((prev) => (prev + 1) % more.profiles.length);
    }, 2600);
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

      {/* 右栏：彻底无外层方框，真实输入法浮层 + 极简前台软件自动切换行 */}
      <div className="stagger-2 open-stage flex flex-col gap-10">
        {/* 上：放大版说吧输入法输入框 + 原生候选条 */}
        <div className="flex flex-col gap-3.5">
          <span className="text-xs font-medium" style={{ color: "var(--si-accent-text)" }}>
            {more.imeBadge}
          </span>

          <div
            className="flex flex-wrap items-center gap-1.5 rounded-[10px] border px-5 py-4 text-base sm:text-lg"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow)",
            }}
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
                <span className="ime-tab-key si-mono ml-auto rounded-[5px] border px-2.5 py-0.5 text-xs">
                  Tab
                </span>
              </>
            )}
          </div>

          <div
            className="inline-flex w-fit flex-wrap items-center gap-1.5 rounded-[8px] border p-1.5 text-sm transition-opacity duration-200"
            style={{
              background: "var(--si-overlay)",
              borderColor: "var(--si-line-strong)",
              boxShadow: "var(--si-shadow-pop)",
              opacity: imeCommitted ? 0.35 : 1,
            }}
          >
            <span
              className="rounded-[5px] px-3 py-1 font-medium"
              style={{ background: "var(--si-accent-soft)", color: "var(--si-accent-text)" }}
            >
              1. {more.imeCandidates[0]}
              <span className="ml-2 text-xs opacity-80">{more.imeHotwordTag}</span>
            </span>
            <span className="px-3 py-1" style={{ color: "var(--si-fg-muted)" }}>
              2. {more.imeCandidates[1]}
            </span>
            <span className="px-3 py-1" style={{ color: "var(--si-fg-muted)" }}>
              3. {more.imeCandidates[2]}
            </span>
          </div>
        </div>

        {/* 下：无线框平铺的按软件自动切听写方案 */}
        <div className="space-y-3 border-t pt-7" style={{ borderColor: "var(--si-line)" }}>
          {more.profiles.map((profile, index) => {
            const isCurrent = index === activeProfile;
            return (
              <div
                key={profile.app}
                className="flex items-center justify-between gap-4 rounded-[8px] px-4 py-3 text-sm transition-all duration-200"
                style={{
                  background: isCurrent ? "var(--si-surface)" : "transparent",
                  boxShadow: isCurrent ? "var(--si-shadow-pop)" : "none",
                  opacity: isCurrent ? 1 : 0.48,
                }}
              >
                <div className="flex items-center gap-3">
                  <span
                    className="h-2 w-2 rounded-full"
                    style={{ background: isCurrent ? "var(--si-accent)" : "var(--si-fg-faint)" }}
                    aria-hidden="true"
                  />
                  <span className="font-semibold" style={{ color: "var(--si-fg)" }}>
                    {profile.app}
                  </span>
                </div>
                <span
                  className="text-xs sm:text-sm"
                  style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-subtle)" }}
                >
                  {profile.mode}
                </span>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
