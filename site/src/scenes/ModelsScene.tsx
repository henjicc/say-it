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
    <div className="grid w-full max-w-[700px] grid-cols-1 items-stretch gap-3.5 sm:grid-cols-[1fr_auto_1fr] sm:gap-5">
      {/* 左：本地语音识别模型 */}
      <div className="flex flex-col gap-2 sm:gap-3">
        <div className="flex items-center gap-2.5 sm:gap-3">
          <svg
            className="h-7 w-7 flex-none overflow-visible sm:h-9 sm:w-9"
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
          <div className="min-w-0 text-left">
            <div className="text-sm font-semibold leading-tight" style={{ color: "var(--si-fg)" }}>
              {demo.asrTitle}
            </div>
            <div className="mt-0.5 text-xs" style={{ color: "var(--si-fg-faint)" }}>
              {demo.asrSub}
            </div>
          </div>
        </div>

        <div className="grid flex-1 grid-cols-2 gap-2 sm:gap-2.5">
          {demo.asrModels.map((model, idx) => {
            const isLit = idx === activeAsr;
            return (
              <div
                key={model.name}
                className="flex flex-col justify-center rounded-[10px] border px-3 py-2 text-left transition-all duration-200 sm:px-3.5 sm:py-3"
                style={{
                  background: "var(--si-surface)",
                  borderColor: isLit ? "var(--si-accent-border)" : "var(--si-line)",
                  boxShadow: isLit ? "var(--si-shadow-pop)" : "none",
                }}
              >
                <div className="text-sm font-semibold" style={{ color: "var(--si-fg)" }}>
                  {model.name}
                </div>
                <div
                  className="mt-0.5 text-xs"
                  style={{ color: isLit ? "var(--si-accent-text)" : "var(--si-fg-subtle)" }}
                >
                  {model.tag}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* 中：脉冲连接流（对齐双侧卡片垂直中轴） */}
      <div className="relative mt-11 hidden h-4 w-12 items-center self-center sm:flex" aria-hidden="true">
        <div className="h-[1px] w-full" style={{ background: "var(--si-line-strong)" }} />
        <span
          className="flow-dot-sm absolute left-0 h-2 w-2 rounded-full"
          style={{ background: "var(--si-accent)" }}
        />
      </div>

      {/* 右：独家微调润色模型（清晰标注基于通义千问 Qwen 微调） */}
      <div className="flex flex-col gap-2 sm:gap-3">
        <div className="flex items-center gap-2.5 sm:gap-3">
          <svg
            className="h-7 w-7 flex-none overflow-visible sm:h-9 sm:w-9"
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
          <div className="min-w-0 text-left">
            <div
              className="text-sm font-semibold leading-tight"
              style={{ color: "var(--si-accent-text)" }}
            >
              {demo.polishTitle}
            </div>
            <div className="mt-0.5 text-xs" style={{ color: "var(--si-fg-faint)" }}>
              {demo.polishSub}
            </div>
          </div>
        </div>

        <div
          className="flex flex-1 flex-col justify-between gap-2.5 rounded-[10px] border px-3.5 py-3 sm:gap-3 sm:px-4 sm:py-3.5"
          style={{
            background: "var(--si-surface)",
            borderColor: "var(--si-line)",
            boxShadow: "var(--si-shadow)",
          }}
        >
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
