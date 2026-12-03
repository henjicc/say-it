import { Cloud, Layers, ShieldCheck } from "lucide-react";
import type { HardwareSummary } from "@/features/models/localModelNeeds";
import { localPolishFits, type UsageMode } from "@/features/onboarding/setup";
import { cn } from "@/lib/cn";

/**
 * 第 2 步 · 选择使用方式（离线模式 / 在线服务 / 自由组合）。
 * 图标统一按选中态高亮强调色、未选中呈中性灰；严格控制每行字数，保证三张卡片分割线齐平。
 */
export function ModeStep({
  mode,
  onMode,
  hardware,
}: {
  mode: UsageMode;
  onMode: (mode: UsageMode) => void;
  hardware: HardwareSummary | undefined;
}) {
  const localRecommended = localPolishFits(hardware);

  const cards = [
    {
      key: "local" as const,
      title: "离线模式",
      sub: "独家本地模型，电脑直跑",
      recommended: localRecommended,
      icon: <ShieldCheck className="h-5 w-5" aria-hidden />,
      pros: [
        "独家微调润色模型，断网免费不限时长",
        "隐私全程留在本机，更懂中文口语整理",
      ],
      notes: [
        "首次使用需下载模型文件",
        "AI 润色建议配备独立显卡或 Apple 芯片",
      ],
    },
    {
      key: "online" as const,
      title: "在线服务",
      sub: "接入第三方云端 API",
      recommended: !localRecommended,
      icon: <Cloud className="h-5 w-5" aria-hidden />,
      pros: [
        "主流云端识别与大模型，覆盖更多语种",
        "不挑电脑配置，免下载本地模型",
      ],
      notes: [
        "需填入第三方服务商 API Key",
        "API 费用由服务商收取，与本软件无关",
      ],
    },
    {
      key: "hybrid" as const,
      title: "自由组合",
      sub: "本地与云端按需混搭",
      recommended: false,
      icon: <Layers className="h-5 w-5" aria-hidden />,
      pros: [
        "识别与润色分开选，自由搭配不绑死",
        "推荐在线识别配独家本地润色，省钱又快",
      ],
      notes: [
        "首次使用需下载对应本地模型",
        "API 费用由服务商收取，与本软件无关",
      ],
    },
  ];

  return (
    <div className="space-y-6" aria-label="选择使用方式">
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">选择使用方式</h1>
        <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          后续可在设置中进行更细致的调整
        </p>
      </div>

      <div role="radiogroup" aria-label="使用方式" className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-3">
        {cards.map((card) => {
          const selected = mode === card.key;
          return (
            <button
              key={card.key}
              type="button"
              role="radio"
              aria-checked={selected}
              onClick={() => onMode(card.key)}
              className={cn(
                "flex cursor-pointer flex-col justify-between gap-5 rounded-[var(--radius-md)] bg-[var(--color-surface)] p-5 text-left transition-colors",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected
                  ? "border border-[var(--color-accent)] ring-1 ring-[var(--color-accent)]"
                  : "border border-[var(--color-line)] hover:border-[var(--color-line-hover)]",
              )}
            >
              <div className="space-y-5">
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2.5">
                    <div
                      className={cn(
                        "flex h-9 w-9 shrink-0 items-center justify-center rounded-[var(--radius-sm)] transition-colors",
                        selected
                          ? "bg-[var(--accent-soft)] text-[var(--color-accent-text)]"
                          : "bg-[var(--color-surface-hover)] text-[var(--color-fg-muted)]",
                      )}
                    >
                      {card.icon}
                    </div>
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span className="text-[15px] font-semibold text-[var(--color-fg)]">{card.title}</span>
                        {card.recommended && (
                          <span className="rounded-[var(--radius-xs)] border border-[var(--accent-soft-border)] bg-[var(--accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-accent-text)]">
                            推荐
                          </span>
                        )}
                      </div>
                      <div className="mt-0.5 truncate text-xs text-[var(--color-fg-muted)]">{card.sub}</div>
                    </div>
                  </div>
                  <span
                    aria-hidden
                    className={cn(
                      "mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border-[1.5px]",
                      selected
                        ? "border-[var(--color-accent)] bg-[var(--color-accent)]"
                        : "border-[var(--color-line-strong)] bg-transparent",
                    )}
                  >
                    {selected && <span className="h-1.5 w-1.5 rounded-full bg-white" />}
                  </span>
                </div>

                <ul className="space-y-2.5 text-[13px] text-[var(--color-fg)]">
                  {card.pros.map((line) => (
                    <li key={line} className="flex items-center gap-2">
                      <span className="text-xs font-bold text-[var(--color-ok)]" aria-hidden>✓</span>
                      <span>{line}</span>
                    </li>
                  ))}
                </ul>
              </div>

              <div className="space-y-1.5 border-t border-[var(--color-line)] pt-3.5 text-[11.5px] leading-snug text-[var(--color-fg-muted)]">
                {card.notes.map((line) => (
                  <div key={line}>
                    · {line}
                  </div>
                ))}
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}
