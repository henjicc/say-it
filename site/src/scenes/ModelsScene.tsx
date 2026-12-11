import type { SiteMessages } from "@site/i18n/messages";
import { SceneInfoColumn } from "@site/components/SceneInfoColumn";

export function ModelsScene({ messages }: { messages: SiteMessages }) {
  const { models } = messages;

  return (
    <div className="split-shell">
      <SceneInfoColumn
        eyebrow={models.eyebrow}
        title={models.title}
        subtitle={models.subtitle}
        points={models.points}
      />

      {/* 右栏：独家模型双算力舱数据流 + SayIt-Polish 三档规格动态卡 + 本地识别生态 */}
      <div className="stagger-2 stage-panel flex flex-col gap-4 p-5 sm:p-6">
        {/* 上半：识别舱 → 脉冲流 → 独家整理舱 */}
        <div
          className="grid grid-cols-1 items-center gap-3 rounded-[10px] border p-4 sm:grid-cols-[1fr_auto_1fr]"
          style={{ background: "var(--si-surface)", borderColor: "var(--si-line)" }}
        >
          <div className="flex items-center gap-3">
            <svg className="h-10 w-10 flex-none overflow-visible" viewBox="0 0 64 64" fill="none" aria-hidden="true">
              <g className="chassis-top">
                <rect x="6" y="16" width="52" height="32" rx="7" fill="var(--si-chassis-top)" />
                <rect x="14" y="28" width="18" height="7" rx="3.5" fill="var(--si-chassis-slot)" />
                <circle className="led-ok" cx="47" cy="31.5" r="4" fill="var(--si-ok)" />
              </g>
            </svg>
            <div className="min-w-0">
              <div className="text-xs font-semibold" style={{ color: "var(--si-fg)" }}>
                {models.asrEngineLabel}
              </div>
              <div className="mt-0.5 truncate text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                {models.asrEngineSub}
              </div>
            </div>
          </div>

          {/* 水平脉冲数据流连线 */}
          <div className="relative hidden h-4 w-14 items-center sm:flex" aria-hidden="true">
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

          <div className="flex items-center gap-3">
            <svg className="h-10 w-10 flex-none overflow-visible" viewBox="0 0 64 64" fill="none" aria-hidden="true">
              <g className="chassis-bot">
                <rect x="6" y="16" width="52" height="32" rx="7" fill="var(--si-chassis-bot)" />
                <rect x="14" y="28" width="18" height="7" rx="3.5" fill="var(--si-chassis-slot)" />
                <circle className="led-ok-2" cx="47" cy="31.5" r="4" fill="var(--si-ok)" />
              </g>
            </svg>
            <div className="min-w-0">
              <div className="text-xs font-semibold" style={{ color: "var(--si-accent-text)" }}>
                {models.polishEngineLabel}
              </div>
              <div className="mt-0.5 truncate text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                {models.polishEngineSub}
              </div>
            </div>
          </div>
        </div>

        {/* 中部：独家 SayIt-Polish 三档规格卡 */}
        <div className="space-y-2.5">
          {models.tiers.map((tier) => (
            <div
              key={tier.name}
              className="rounded-[8px] border px-4 py-3"
              style={{
                background: "var(--si-surface)",
                borderColor: tier.recommended ? "var(--si-accent-border)" : "var(--si-line)",
              }}
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold sm:text-sm" style={{ color: "var(--si-fg)" }}>
                    {tier.name}
                  </span>
                  <span
                    className="rounded-[4px] px-1.5 py-0.5 text-xs font-medium"
                    style={{
                      background: tier.recommended ? "var(--si-accent-soft)" : "var(--si-stage)",
                      color: tier.recommended ? "var(--si-accent-text)" : "var(--si-fg-subtle)",
                    }}
                  >
                    {tier.badge}
                  </span>
                </div>
                <span className="si-mono text-xs" style={{ color: "var(--si-fg-subtle)" }}>
                  {tier.vram}
                </span>
              </div>

              <div className="mt-2 flex items-center gap-3">
                <div
                  className="h-1.5 flex-1 overflow-hidden rounded-full"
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
                <span className="text-xs" style={{ color: "var(--si-fg-muted)" }}>
                  {tier.desc}
                </span>
              </div>
            </div>
          ))}
        </div>

        {/* 底部：本地与插件兼容生态条 */}
        <div className="flex flex-wrap items-center gap-1.5 pt-1 text-xs">
          <span className="mr-1 font-medium" style={{ color: "var(--si-fg-subtle)" }}>
            {models.ecosystemLabel}
          </span>
          {models.ecosystemChips.map((chip) => (
            <span
              key={chip}
              className="rounded-[5px] border px-2 py-0.5"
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
    </div>
  );
}
