import { useId, useMemo } from "react";
import { findModelIcon, findProviderIcon, renderBrandIconSvg, type BrandIconTheme } from "@henjicc/ai-sdk/icons";
import type { SiteMessages } from "@site/i18n/messages";

function brandSvg(id: string, theme: BrandIconTheme, idPrefix: string): string {
  const asset = id === "openai" || id === "gemini" ? findModelIcon(id) : (findProviderIcon(id) ?? findModelIcon(id));
  return asset ? renderBrandIconSvg(asset, { variant: "color", theme, idPrefix }) : "";
}

export function OnlineModels({ messages, tone }: { messages: SiteMessages; tone: BrandIconTheme }) {
  const { providers } = messages.onlineDemo;
  const baseId = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const icons = useMemo(() => providers.map((item, i) => brandSvg(item.id, tone, `site_${baseId}_${i}`)), [baseId, providers, tone]);
  return (
    <ul className="brands">
      {providers.map((provider, index) => (
        <li key={provider.id}>
          <span aria-hidden="true" dangerouslySetInnerHTML={{ __html: icons[index] }} />
          {provider.name}
        </li>
      ))}
    </ul>
  );
}
