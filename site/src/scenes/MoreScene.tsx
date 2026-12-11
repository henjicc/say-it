import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

export function MoreScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const demo = messages.moreDemo;
  const [imeCommitted, setImeCommitted] = useState(false);
  const [activeProfile, setActiveProfile] = useState(0);

  useEffect(() => {
    if (!active) return;
    const imeTimer = window.setInterval(() => {
      setImeCommitted((prev) => !prev);
    }, 2400);
    const profTimer = window.setInterval(() => {
      setActiveProfile((prev) => (prev + 1) % demo.profiles.length);
    }, 2600);
    return () => {
      window.clearInterval(imeTimer);
      window.clearInterval(profTimer);
    };
  }, [active, demo.profiles.length]);

  return (
    <div className="flex w-full max-w-[740px] flex-col gap-7">
      {/* 上：说吧输入法 + 原生候选条 */}
      <div className="flex flex-col gap-3">
        <span className="text-xs font-medium" style={{ color: "var(--si-accent-text)" }}>
          {demo.imeBadge}
        </span>

        <div
          className="flex flex-wrap items-center gap-1.5 rounded-[10px] border px-5 py-4 text-base sm:text-lg"
          style={{
            background: "var(--si-surface)",
            borderColor: "var(--si-line-strong)",
            boxShadow: "var(--si-shadow)",
          }}
        >
          <span style={{ color: "var(--si-fg)" }}>{demo.imePrefix}</span>
          {imeCommitted ? (
            <span className="font-medium" style={{ color: "var(--si-accent-text)" }}>
              {demo.imeCommitted}
              <span className="fd-caret" />
            </span>
          ) : (
            <>
              <span
                className="border-b-2 pb-0.5 font-medium"
                style={{ borderColor: "var(--si-accent)", color: "var(--si-fg)" }}
              >
                {demo.imePinyin}
              </span>
              <span style={{ color: "var(--si-fg-faint)" }}>{demo.imeGhost}</span>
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
            1. {demo.imeCandidates[0]}
            <span className="ml-2 text-xs opacity-80">{demo.imeHotwordTag}</span>
          </span>
          <span className="px-3 py-1" style={{ color: "var(--si-fg-muted)" }}>
            2. {demo.imeCandidates[1]}
          </span>
          <span className="px-3 py-1" style={{ color: "var(--si-fg-muted)" }}>
            3. {demo.imeCandidates[2]}
          </span>
        </div>
      </div>

      {/* 下：按前台软件自动切换听写方案（横向 3 列，贴合上下构图比例） */}
      <div
        className="grid grid-cols-1 gap-3 border-t pt-6 sm:grid-cols-3"
        style={{ borderColor: "var(--si-line)" }}
      >
        {demo.profiles.map((profile, index) => {
          const isCurrent = index === activeProfile;
          return (
            <div
              key={profile.app}
              className="rounded-[10px] border px-4 py-3.5 text-left transition-all duration-200"
              style={{
                background: isCurrent ? "var(--si-surface)" : "transparent",
                borderColor: isCurrent ? "var(--si-accent-border)" : "var(--si-line)",
                boxShadow: isCurrent ? "var(--si-shadow-pop)" : "none",
                opacity: isCurrent ? 1 : 0.52,
              }}
            >
              <div className="flex items-center gap-2">
                <span
                  className="h-2 w-2 flex-none rounded-full"
                  style={{ background: isCurrent ? "var(--si-accent)" : "var(--si-fg-faint)" }}
                  aria-hidden="true"
                />
                <span className="text-sm font-semibold" style={{ color: "var(--si-fg)" }}>
                  {profile.app}
                </span>
              </div>
              <div
                className="mt-1.5 text-xs"
                style={{ color: isCurrent ? "var(--si-accent-text)" : "var(--si-fg-subtle)" }}
              >
                {profile.mode}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
