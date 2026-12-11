import { useEffect, useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

export function ModelsScene({
  messages,
  active,
}: {
  messages: SiteMessages;
  active: boolean;
}) {
  const demo = messages.modelsDemo;
  const [activeAsr, setActiveAsr] = useState(0);

  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      setActiveAsr((prev) => (prev + 1) % demo.asrModels.length);
    }, 1800);
    return () => window.clearInterval(timer);
  }, [active, demo.asrModels.length]);

  return (
    <div className="grid w-full max-w-[600px] grid-cols-1 items-center gap-5 sm:grid-cols-[1fr_auto_1fr]">
      {/* 左：本地语音识别模型 */}
      <div className="flex flex-col gap-2.5">
        <div className="flex items-center gap-2.5 pb-1">
          <svg
            className="h-8 w-8 flex-none overflow-visible"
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
          <span className="text-sm font-semibold" style={{ color: "var(--si-fg)" }}>
            {demo.asrTitle}
          </span>
        </div>

        <div className="grid grid-cols-2 gap-2">
          {demo.asrModels.map((model, idx) => {
            const isLit = idx === activeAsr;
            return (
              <div
                key={model.name}
                className="rounded-[8px] border px-3 py-2.5 transition-all duration-200"
                style={{
                  background: "var(--si-surface)",
                  borderColor: isLit ? "var(--si-accent-border)" : "var(--si-line)",
                  boxShadow: isLit ? "var(--si-shadow-pop)" : "none",
                }}
              >
                <div className="text-xs font-semibold" style={{ color: "var(--si-fg)" }}>
                  {model.name}
                </div>
                <div
                  className="mt-0.5 text-[11px]"
                  style={{ color: isLit ? "var(--si-accent-text)" : "var(--si-fg-subtle)" }}
                >
                  {model.tag}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 中：脉冲连接流 */}
      <div className="relative hidden h-4 w-12 items-center sm:flex" aria-hidden="true">
        <div className="h-[1px] w-full" style={{ background: "var(--si-line-strong)" }} />
        <span
          className="flow-dot-sm absolute left-0 h-2 w-2 rounded-full"
          style={{ background: "var(--si-accent)" }}
        />
      </div>

      {/* 右：独家微调润色模型 */}
      <div className="flex flex-col gap-3">
        <div className="flex items-center gap-2.5 pb-0.5">
          <svg
            className="h-8 w-8 flex-none overflow-visible"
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
          <span className="text-sm font-semibold" style={{ color: "var(--si-accent-text)" }}>
            {demo.polishTitle}
          </span>
        </div>

        <div className="space-y-3">
          {demo.polishTiers.map((tier) => (
            <div key={tier.name} className="space-y-1.5">
              <div className="flex items-baseline justify-between gap-2 text-xs">
                <div className="flex items-center gap-1.5">
                  <span className="font-semibold" style={{ color: "var(--si-fg)" }}>
                    {tier.name}
                  </span>
                  <span
                    className="rounded-[4px] px-1.5 py-0.5 text-[11px] font-medium"
                    style={{
                      background: tier.recommended ? "var(--si-accent-soft)" : "var(--si-surface-2)",
                      color: tier.recommended ? "var(--si-accent-text)" : "var(--si-fg-subtle)",
                    }}
                  >
                    {tier.tag}
                  </span>
                </div>
                <span className="si-mono text-[11px]" style={{ color: "var(--si-fg-subtle)" }}>
                  {tier.vram}
                </span>
              </div>
              <div
                className="h-1.5 w-full overflow-hidden rounded-full"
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
      </div>
    </div>
  );
}
