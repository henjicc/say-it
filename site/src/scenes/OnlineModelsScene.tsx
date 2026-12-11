import { useEffect, useId, useMemo, useState } from "react";
import {
  findModelIcon,
  findProviderIcon,
  renderBrandIconSvg,
  type BrandIconTheme,
} from "@henjicc/ai-sdk/icons";
import type { SiteMessages } from "@site/i18n/messages";

function resolveBrandSvg(id: string, theme: BrandIconTheme, idPrefix: string): string | null {
  const asset =
    id === "openai" || id === "gemini"
      ? findModelIcon(id)
      : findProviderIcon(id) ?? findModelIcon(id);
  if (!asset) return null;
  return renderBrandIconSvg(asset, { variant: "color", theme, idPrefix });
}

export function OnlineModelsScene({
  messages,
  tone,
  active,
  onOpenSkillModal,
}: {
  messages: SiteMessages;
  tone: "light" | "dark";
  active: boolean;
  onOpenSkillModal: () => void;
}) {
  const demo = messages.onlineDemo;
  const baseId = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const [highlightIndex, setHighlightIndex] = useState(0);

  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => {
      setHighlightIndex((prev) => (prev + 1) % demo.providers.length);
    }, 1500);
    return () => window.clearInterval(timer);
  }, [active, demo.providers.length]);

  const svgs = useMemo(
    () =>
      demo.providers.map((item, idx) =>
        resolveBrandSvg(item.id, tone, `site_${baseId}_${idx}`),
      ),
    [baseId, demo.providers, tone],
  );

  return (
    <div className="flex w-full max-w-[680px] flex-col items-center gap-3.5 sm:gap-4">
      <div className="grid w-full grid-cols-2 gap-2 sm:grid-cols-5 sm:gap-3">
        {demo.providers.map((provider, index) => {
          const isLit = index === highlightIndex;
          const svg = svgs[index];
          return (
            <div
              key={provider.id}
              className="flex flex-row items-center justify-start gap-2.5 rounded-[10px] border px-3 py-2.5 transition-all duration-300 sm:flex-col sm:justify-center sm:px-3 sm:py-4"
              style={{
                background: "var(--si-surface)",
                borderColor: isLit ? "var(--si-accent-border)" : "var(--si-line)",
                boxShadow: isLit ? "var(--si-shadow-pop)" : "none",
                transform: isLit ? "translateY(-2px)" : "translateY(0)",
              }}
            >
              {svg && (
                <span
                  aria-hidden="true"
                  className="inline-flex h-5 w-5 flex-none items-center justify-center sm:h-7 sm:w-7 [&>svg]:h-full [&>svg]:w-full"
                  dangerouslySetInnerHTML={{ __html: svg }}
                />
              )}
              <span
                className="truncate text-xs font-medium sm:text-sm"
                style={{ color: isLit ? "var(--si-fg)" : "var(--si-fg-muted)" }}
              >
                {provider.name}
              </span>
            </div>
          );
        })}
      </div>

      <div className="flex flex-wrap items-center justify-center gap-2.5 text-xs sm:text-sm">
        <span style={{ color: "var(--si-fg-subtle)" }}>{demo.customNote}</span>
        <button
          type="button"
          onClick={onOpenSkillModal}
          className="inline-flex cursor-pointer items-center gap-1 rounded-[6px] border px-2.5 py-1 text-xs font-medium transition-colors hover:opacity-90"
          style={{
            background: "var(--si-accent-soft)",
            borderColor: "var(--si-accent-border)",
            color: "var(--si-accent-text)",
          }}
        >
          <span>{demo.skillCta}</span>
          <span aria-hidden="true">↗</span>
        </button>
      </div>
    </div>
  );
}
