import { useState } from "react";
import type { SiteMessages } from "@site/i18n/messages";

export function LocalModels({ messages }: { messages: SiteMessages }) {
  const copy = messages.local;
  const [tier, setTier] = useState(1);
  return (
    <div className="local">
      <div>
        <h3>{copy.polishTitle}</h3>
        <div className="vram" role="group" aria-label={copy.vramLabel}>
          <span>{copy.vramLabel}</span>
          {copy.tiers.map((item, index) => (
            <button key={item.vram} type="button" aria-pressed={index === tier} onClick={() => setTier(index)}>{item.vram}</button>
          ))}
        </div>
        <p className="tier"><b>{copy.tiers[tier].name}</b><span>{copy.tiers[tier].tag}</span></p>
      </div>
      <div>
        <h3>{copy.asrTitle}</h3>
        <ul className="asr">
          {copy.asr.map((model) => <li key={model.name}><b>{model.name}</b><span>{model.tag}</span></li>)}
        </ul>
      </div>
    </div>
  );
}
