import type { SiteMessages } from "@site/i18n/messages";

export function ModelsScene({ messages }: { messages: SiteMessages }) {
  const demo = messages.modelsDemo;

  return (
    <div className="flex w-full max-w-[720px] flex-col gap-7">
      {/* 双算力舱图形 + 脉冲数据流 */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="flex items-center gap-3.5">
          <svg
            className="h-12 w-12 flex-none overflow-visible sm:h-14 sm:w-14"
            viewBox="0 0 64 64"
            fill="none"
            aria-hidden="true"
          >
            <g className="chassis-top">
              <rect x="4" y="14" width="56" height="36" rx="8" fill="var(--si-chassis-top)" />
              <rect x="13" y="28" width="20" height="8" rx="4" fill="var(--si-chassis-slot)" />
              <circle className="led-ok" cx="48" cy="32" r="4.5" fill="var(--si-ok)" />
            </g>
          </svg>
          <span className="text-sm font-semibold sm:text-base" style={{ color: "var(--si-fg)" }}>
            {demo.asrLabel}
          </span>
        </div>

        <div className="relative hidden h-4 w-24 items-center sm:flex" aria-hidden="true">
          <div className="h-[1px] w-full" style={{ background: "var(--si-line-strong)" }} />
          <span
            className="flow-dot absolute left-0 h-2 w-2 rounded-full"
            style={{ background: "var(--si-accent)" }}
          />
          <span
            className="flow-dot absolute left-0 h-2 w-2 rounded-full"
            style={{ background: "var(--si-accent)", animationDelay: "0.9s" }}
          />
        </div>

        <div className="flex items-center gap-3.5">
          <svg
            className="h-12 w-12 flex-none overflow-visible sm:h-14 sm:w-14"
            viewBox="0 0 64 64"
            fill="none"
            aria-hidden="true"
          >
            <g className="chassis-bot">
              <rect x="4" y="14" width="56" height="36" rx="8" fill="var(--si-chassis-bot)" />
              <rect x="13" y="28" width="20" height="8" rx="4" fill="var(--si-chassis-slot)" />
              <circle className="led-ok-2" cx="48" cy="32" r="4.5" fill="var(--si-ok)" />
            </g>
          </svg>
          <span
            className="text-sm font-semibold sm:text-base"
            style={{ color: "var(--si-accent-text)" }}
          >
            {demo.polishLabel}
          </span>
        </div>
      </div>

      {/* 三档独家模型速度条 */}
      <div className="space-y-4">
        {demo.tiers.map((tier) => (
          <div key={tier.name} className="space-y-2">
            <div className="flex items-baseline justify-between gap-3">
              <div className="flex items-center gap-2.5">
                <span className="text-sm font-semibold sm:text-base" style={{ color: "var(--si-fg)" }}>
                  {tier.name}
                </span>
                <span
                  className="rounded-[4px] px-2 py-0.5 text-xs font-medium"
                  style={{
                    background: tier.recommended ? "var(--si-accent-soft)" : "var(--si-surface-2)",
                    color: tier.recommended ? "var(--si-accent-text)" : "var(--si-fg-subtle)",
                  }}
                >
                  {tier.tag}
                </span>
              </div>
              <span className="si-mono text-xs sm:text-sm" style={{ color: "var(--si-fg-subtle)" }}>
                {tier.vram}
              </span>
            </div>

            <div
              className="h-2 w-full overflow-hidden rounded-full"
              style={{ background: "var(--si-surface-2)" }}
            >
              <div
                className="speed-fill h-full rounded-full"
                style={{
                  width: `${tier.speedPct}%`,
                  background: tier.recommended ? "var(--si-accent)" : "var(--si-fg-faint)",
                }}
              />
            </div>
          </div>
        ))}
      </div>

      {/* 本地识别生态居中一行 */}
      <div className="flex flex-wrap items-center justify-center gap-2 text-xs sm:text-sm">
        {demo.ecosystem.map((chip) => (
          <span
            key={chip}
            className="rounded-[6px] border px-3 py-1"
            style={{
              background: "var(--si-surface)",
              borderColor: "var(--si-line)",
              color: "var(--si-fg-muted)",
            }}
          >
            {chip}
          </span>
        ))}
      </div>
    </div>
  );
}
