import type { HardwareSummary } from "@/features/models/localModelNeeds";
import { localPolishFits, type UsageMode } from "@/features/onboarding/setup";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

/**
 * 第 2 步 · 选择使用方式（离线模式 / 在线服务 / 自由组合）。
 * 单色高对比卡片与等宽模式标签，严格控制每行字数，保证三张卡片分割线齐平。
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
  const t = useT();
  const localRecommended = localPolishFits(hardware);

  const cards = [
    {
      key: "local" as const,
      code: "LOCAL",
      title: t("onboarding.mode.local.title"),
      sub: t("onboarding.mode.local.sub"),
      recommended: localRecommended,
      pros: [
        t("onboarding.mode.local.pro1"),
        t("onboarding.mode.local.pro2"),
      ],
      notes: [
        t("onboarding.mode.local.note1"),
        t("onboarding.mode.local.note2"),
      ],
    },
    {
      key: "online" as const,
      code: "CLOUD",
      title: t("onboarding.mode.online.title"),
      sub: t("onboarding.mode.online.sub"),
      recommended: !localRecommended,
      pros: [
        t("onboarding.mode.online.pro1"),
        t("onboarding.mode.online.pro2"),
      ],
      notes: [
        t("onboarding.mode.online.note1"),
        t("onboarding.mode.note.apiBilling"),
      ],
    },
    {
      key: "hybrid" as const,
      code: "HYBRID",
      title: t("onboarding.mode.hybrid.title"),
      sub: t("onboarding.mode.hybrid.sub"),
      recommended: false,
      pros: [
        t("onboarding.mode.hybrid.pro1"),
        t("onboarding.mode.hybrid.pro2"),
      ],
      notes: [
        t("onboarding.mode.hybrid.note1"),
        t("onboarding.mode.note.apiBilling"),
      ],
    },
  ];

  return (
    <div className="space-y-6" aria-label={t("onboarding.mode.title")}>
      <div className="space-y-1.5 text-center">
        <h1 className="text-[22px] leading-[1.3] font-semibold tracking-tight text-[var(--color-fg)]">
          {t("onboarding.mode.title")}
        </h1>
        <p className="flex min-h-[24px] items-center justify-center text-[13.5px] leading-[1.55] text-[var(--color-fg-muted)]">
          {t("onboarding.mode.subtitle")}
        </p>
      </div>

      <div role="radiogroup" aria-label={t("onboarding.mode.groupLabel")} className="grid grid-cols-1 items-stretch gap-4 md:grid-cols-3">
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
                "ob-card ob-card-interactive flex cursor-pointer flex-col justify-between gap-5 p-5 text-left",
                "focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]",
                selected && "is-selected",
              )}
            >
              <div className="space-y-4">
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="text-[15px] font-semibold text-[var(--color-fg)]">{card.title}</span>
                      {card.recommended && (
                        <span className="rounded-[var(--radius-xs)] bg-[var(--accent-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--color-accent-text)]">
                          {t("onboarding.mode.recommended")}
                        </span>
                      )}
                    </div>
                    <div className="mt-0.5 truncate text-xs text-[var(--color-fg-muted)]">{card.sub}</div>
                  </div>
                  <span
                    aria-hidden
                    className={cn(
                      "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border",
                      selected
                        ? "border-[var(--color-accent)] bg-[var(--color-accent)]"
                        : "border-[var(--color-line-strong)] bg-transparent",
                    )}
                  >
                    {selected && <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-accent-contrast)]" />}
                  </span>
                </div>

                <div className="font-mono text-[10px] tracking-wider text-[var(--color-fg-faint)]" aria-hidden>
                  {card.code}
                </div>

                <ul className="space-y-2 text-[13px] text-[var(--color-fg)]">
                  {card.pros.map((line) => (
                    <li key={line} className="flex items-start gap-2">
                      <span className="text-[var(--color-ok)]" aria-hidden>✓</span>
                      <span>{line}</span>
                    </li>
                  ))}
                </ul>
              </div>

              <div className="space-y-1 border-t border-[var(--color-line)] pt-3 text-[11.5px] leading-snug text-[var(--color-fg-subtle)]">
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
